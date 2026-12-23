use redis::{aio::ConnectionManager, AsyncCommands, Script};
use uuid::Uuid;

use crate::error::AppResult;

const RIDER_GEO_KEY: &str = "riders:geo";
const DISPATCH_STREAM_KEY: &str = "dispatch:stream";
const DISPATCH_GROUP: &str = "dispatch_workers";

#[derive(Clone)]
pub struct RedisStore {
    conn: ConnectionManager,
}

impl RedisStore {
    pub async fn connect(redis_url: &str) -> AppResult<Self> {
        let client = redis::Client::open(redis_url)?;
        let conn = ConnectionManager::new(client).await?;
        Ok(Self { conn })
    }

    pub async fn ping(&self) -> AppResult<()> {
        let mut conn = self.conn.clone();
        let _: String = redis::cmd("PING").query_async(&mut conn).await?;
        Ok(())
    }

    /// Updates rider coordinates in Redis GEO and sets a heartbeat key with TTL.
    pub async fn upsert_rider_location(
        &self,
        rider_id: Uuid,
        lat: f64,
        lng: f64,
        offline_ttl_secs: i64,
    ) -> AppResult<()> {
        let mut conn = self.conn.clone();
        let member = rider_id.to_string();
        let _: () = redis::cmd("GEOADD")
            .arg(RIDER_GEO_KEY)
            .arg(lng)
            .arg(lat)
            .arg(&member)
            .query_async(&mut conn)
            .await?;

        let hb_key = format!("rider:hb:{member}");
        let _: () = conn.set_ex(hb_key, "1", offline_ttl_secs as u64).await?;
        Ok(())
    }

    /// Removes an offline rider from Redis GEO.
    pub async fn remove_rider_geo(&self, rider_id: Uuid) -> AppResult<()> {
        let mut conn = self.conn.clone();
        let _: () = conn.zrem(RIDER_GEO_KEY, rider_id.to_string()).await?;
        Ok(())
    }

    /// Finds nearby riders within `radius_km` sorted ascending by distance.
    pub async fn nearby_riders(
        &self,
        lat: f64,
        lng: f64,
        radius_km: f64,
        limit: usize,
    ) -> AppResult<Vec<(Uuid, f64)>> {
        let mut conn = self.conn.clone();
        let raw: Vec<(String, f64)> = redis::cmd("GEOSEARCH")
            .arg(RIDER_GEO_KEY)
            .arg("FROMLONLAT")
            .arg(lng)
            .arg(lat)
            .arg("BYRADIUS")
            .arg(radius_km)
            .arg("km")
            .arg("ASC")
            .arg("COUNT")
            .arg(limit)
            .arg("WITHDIST")
            .query_async(&mut conn)
            .await?;

        let mut out = Vec::with_capacity(raw.len());
        for (id_str, dist_km) in raw {
            if let Ok(id) = Uuid::parse_str(&id_str) {
                out.push((id, dist_km));
            }
        }
        Ok(out)
    }

    /// Ensures the Redis Stream consumer group exists.
    pub async fn ensure_dispatch_group(&self) -> AppResult<()> {
        let mut conn = self.conn.clone();
        let res: redis::RedisResult<String> = redis::cmd("XGROUP")
            .arg("CREATE")
            .arg(DISPATCH_STREAM_KEY)
            .arg(DISPATCH_GROUP)
            .arg("0")
            .arg("MKSTREAM")
            .query_async(&mut conn)
            .await;

        match res {
            Ok(_) => Ok(()),
            Err(e) if e.to_string().contains("BUSYGROUP") => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Enqueues an order ID onto the dispatch Redis Stream.
    pub async fn enqueue_dispatch(&self, order_id: Uuid) -> AppResult<String> {
        let mut conn = self.conn.clone();
        let id: String = redis::cmd("XADD")
            .arg(DISPATCH_STREAM_KEY)
            .arg("*")
            .arg("order_id")
            .arg(order_id.to_string())
            .query_async(&mut conn)
            .await?;
        Ok(id)
    }

    /// Reads up to `count` pending/new messages from the dispatch consumer group.
    pub async fn read_dispatch_group(
        &self,
        consumer_name: &str,
        count: usize,
        block_ms: usize,
    ) -> AppResult<Vec<(String, Uuid)>> {
        let mut conn = self.conn.clone();
        let reply: redis::streams::StreamReadReply = redis::cmd("XREADGROUP")
            .arg("GROUP")
            .arg(DISPATCH_GROUP)
            .arg(consumer_name)
            .arg("COUNT")
            .arg(count)
            .arg("BLOCK")
            .arg(block_ms)
            .arg("STREAMS")
            .arg(DISPATCH_STREAM_KEY)
            .arg(">")
            .query_async(&mut conn)
            .await?;

        let mut items = Vec::new();
        for key in reply.keys {
            for entry in key.ids {
                if let Some(val) = entry.map.get("order_id") {
                    if let Ok(id_str) = redis::from_redis_value::<String>(val) {
                        if let Ok(order_id) = Uuid::parse_str(&id_str) {
                            items.push((entry.id, order_id));
                        }
                    }
                }
            }
        }
        Ok(items)
    }

    pub async fn ack_dispatch(&self, message_id: &str) -> AppResult<()> {
        let mut conn = self.conn.clone();
        let _: i64 = redis::cmd("XACK")
            .arg(DISPATCH_STREAM_KEY)
            .arg(DISPATCH_GROUP)
            .arg(message_id)
            .query_async(&mut conn)
            .await?;
        Ok(())
    }

    /// Distributed sliding-window rate limiter using atomic Lua script.
    /// Returns `(allowed, remaining, retry_after_secs)`.
    pub async fn check_rate_limit(
        &self,
        key: &str,
        limit: u64,
        window_secs: u64,
    ) -> AppResult<(bool, u64, u64)> {
        let mut conn = self.conn.clone();
        let script = Script::new(
            r#"
            local current = redis.call("INCR", KEYS[1])
            if current == 1 then
                redis.call("EXPIRE", KEYS[1], ARGV[2])
            end
            local ttl = redis.call("TTL", KEYS[1])
            if ttl < 0 then ttl = tonumber(ARGV[2]) end
            if current > tonumber(ARGV[1]) then
                return {0, 0, ttl}
            end
            return {1, tonumber(ARGV[1]) - current, ttl}
            "#,
        );

        let res: Vec<i64> = script
            .key(format!("rl:{key}"))
            .arg(limit as i64)
            .arg(window_secs as i64)
            .invoke_async(&mut conn)
            .await?;

        let allowed = res.first().copied().unwrap_or(1) == 1;
        let remaining = res.get(1).copied().unwrap_or(0).max(0) as u64;
        let retry_after = res.get(2).copied().unwrap_or(1).max(1) as u64;
        Ok((allowed, remaining, retry_after))
    }
}
