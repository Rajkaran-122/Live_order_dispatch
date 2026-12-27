import React, { useEffect, useState } from 'react';
import { api, AuthResponse, OfferItem, Order, Restaurant, Role } from './api/client';

function TomatoLogo() {
  return (
    <svg width="28" height="28" viewBox="0 0 32 32" fill="none" aria-hidden="true">
      <circle cx="16" cy="18" r="11" fill="#E23744" />
      <path
        d="M16 5C14.5 5 13 6.5 12.5 8C14 7.5 15.5 7.5 16 7.5C16.5 7.5 18 7.5 19.5 8C19 6.5 17.5 5 16 5Z"
        fill="#238B57"
      />
      <path d="M16 3V7" stroke="#238B57" strokeWidth="2" strokeLinecap="round" />
      <circle cx="12" cy="15" r="2" fill="#FF6B57" opacity="0.65" />
    </svg>
  );
}

export function App() {
  const [auth, setAuth] = useState<AuthResponse | null>(null);
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [fullName, setFullName] = useState('');
  const [role, setRole] = useState<Role>('customer');
  const [error, setError] = useState<string | null>(null);

  const [restaurants, setRestaurants] = useState<Restaurant[]>([]);
  const [orders, setOrders] = useState<Order[]>([]);
  const [offers, setOffers] = useState<OfferItem[]>([]);
  const [riderId, setRiderId] = useState<string | null>(null);
  const [riderCapacity, setRiderCapacity] = useState<{ active: number; max: number } | null>(null);
  const [trackingLog, setTrackingLog] = useState<string[]>([]);
  const [supportQ, setSupportQ] = useState('');
  const [supportA, setSupportA] = useState('');

  useEffect(() => {
    api.listRestaurants().then(setRestaurants).catch(() => {});
  }, []);

  useEffect(() => {
    if (!auth) return;
    api.listOrders(auth.token).then(setOrders).catch((e) => setError(e.message));
    if (auth.role === 'rider') {
      api.getRiderProfile(auth.token).then((p) => {
        setRiderId(p.id);
        setRiderCapacity({ active: p.active_orders_count, max: p.capacity });
        api.listRiderOffers(auth.token, p.id).then((r) => setOffers(r.offers));
      });
    }
  }, [auth]);

  const handleAuth = async (isRegister: boolean) => {
    setError(null);
    try {
      const res = isRegister
        ? await api.register(email, password, fullName, role)
        : await api.login(email, password);
      setAuth(res);
    } catch (e: unknown) {
      setError(e instanceof Error ? e.message : 'Authentication failed');
    }
  };

  const startTracking = (orderId: string) => {
    setTrackingLog([`Connecting SSE stream for order ${orderId.slice(0, 8)}...`]);
    const es = new EventSource(`/api/orders/${orderId}/track`);
    es.onmessage = (ev) => {
      setTrackingLog((prev) => [...prev.slice(-8), ev.data]);
    };
    es.addEventListener('snapshot', (ev) => {
      setTrackingLog((prev) => [...prev.slice(-8), `SNAPSHOT: ${(ev as MessageEvent).data}`]);
    });
    es.addEventListener('location_update', (ev) => {
      setTrackingLog((prev) => [...prev.slice(-8), `LOCATION: ${(ev as MessageEvent).data}`]);
    });
  };

  if (!auth) {
    return (
      <div className="auth-wrapper">
        <div className="auth-card">
          <div className="brand-header">
            <TomatoLogo />
            <h1 className="brand-title">DispatchFlow</h1>
          </div>
          <p className="brand-subtitle">Tomato Live · Real-Time Food Delivery &amp; Dispatch</p>
          {error && <div className="alert-error">{error}</div>}
          <div className="stack">
            <input
              placeholder="Email address"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
            />
            <input
              type="password"
              placeholder="Password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
            <input
              placeholder="Full name (for registration)"
              value={fullName}
              onChange={(e) => setFullName(e.target.value)}
            />
            <select value={role} onChange={(e) => setRole(e.target.value as Role)}>
              <option value="customer">Customer</option>
              <option value="restaurant">Restaurant</option>
              <option value="rider">Rider</option>
            </select>
            <div className="row">
              <button style={{ flex: 1 }} onClick={() => handleAuth(false)}>
                Sign In
              </button>
              <button className="secondary" style={{ flex: 1 }} onClick={() => handleAuth(true)}>
                Create Account
              </button>
            </div>
          </div>
        </div>
      </div>
    );
  }

  const activeCount = orders.filter(
    (o) => o.status !== 'DELIVERED' && o.status !== 'CANCELLED'
  ).length;

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand-header">
          <TomatoLogo />
          <div>
            <div className="brand-title">DispatchFlow</div>
            <div style={{ fontSize: '0.8rem', color: 'var(--text-secondary)' }}>
              <span className="live-dot" />
              {auth.email}
            </div>
          </div>
        </div>
        <div className="row">
          <span className="status-badge status-PICKED_UP">{auth.role}</span>
          <button className="secondary" onClick={() => setAuth(null)}>
            Sign Out
          </button>
        </div>
      </header>

      {error && <div className="alert-error">{error}</div>}

      <section className="kpi-grid">
        <div className="kpi-card">
          <div className="kpi-label">Total Orders</div>
          <div className="kpi-value">{orders.length}</div>
        </div>
        <div className="kpi-card">
          <div className="kpi-label">Active Orders</div>
          <div className="kpi-value">{activeCount}</div>
        </div>
        {auth.role === 'rider' && riderCapacity && (
          <div className="kpi-card">
            <div className="kpi-label">Rider Capacity</div>
            <div className="kpi-value">
              {riderCapacity.active} / {riderCapacity.max}
            </div>
          </div>
        )}
        {auth.role === 'rider' && (
          <div className="kpi-card">
            <div className="kpi-label">Pending Offers</div>
            <div className="kpi-value">{offers.length}</div>
          </div>
        )}
      </section>

      <div className="main-grid two-col">
        <div className="stack">
          {auth.role === 'customer' && (
            <section className="card">
              <h2>Restaurants Near You</h2>
              {restaurants.length === 0 && (
                <p style={{ color: 'var(--text-secondary)', margin: 0 }}>
                  No restaurants available yet.
                </p>
              )}
              {restaurants.map((r) => (
                <div key={r.id} className="list-item">
                  <div>
                    <strong>{r.name}</strong>
                    <div style={{ fontSize: '0.8rem', color: 'var(--text-secondary)' }}>
                      {r.lat.toFixed(4)}, {r.lng.toFixed(4)}
                    </div>
                  </div>
                  <button
                    onClick={async () => {
                      const ord = await api.createOrder(
                        auth.token,
                        r.id,
                        r.lat + 0.01,
                        r.lng + 0.01
                      );
                      setOrders((prev) => [ord, ...prev]);
                    }}
                  >
                    Order Meal (₹250)
                  </button>
                </div>
              ))}
            </section>
          )}

          {auth.role === 'rider' && riderId && (
            <section className="card">
              <div className="row space-between" style={{ marginBottom: '0.75rem' }}>
                <h2 style={{ margin: 0 }}>Rider Dispatch</h2>
                <button
                  onClick={() => api.reportRiderLocation(auth.token, riderId, 12.9716, 77.5946)}
                >
                  Ping GPS Location
                </button>
              </div>
              {offers.length === 0 && (
                <p style={{ color: 'var(--text-secondary)', margin: 0 }}>
                  No pending offers right now.
                </p>
              )}
              {offers.map((o) => (
                <div key={o.offer_id} className="list-item">
                  <div>
                    <strong>Order #{o.order_id.slice(0, 8)}</strong>
                    <div style={{ marginTop: '0.2rem' }}>
                      <span className="status-badge status-PENDING">PENDING OFFER</span>
                    </div>
                  </div>
                  <button onClick={() => api.acceptOffer(auth.token, riderId, o.offer_id)}>
                    Accept Offer
                  </button>
                </div>
              ))}
            </section>
          )}

          <section className="card">
            <h2>Orders</h2>
            {orders.length === 0 && (
              <p style={{ color: 'var(--text-secondary)', margin: 0 }}>No orders found.</p>
            )}
            {orders.map((o) => (
              <div key={o.id} className="list-item">
                <div>
                  <strong>#{o.id.slice(0, 8)}</strong>
                  <div className="row" style={{ marginTop: '0.25rem' }}>
                    <span className={`status-badge status-${o.status}`}>{o.status}</span>
                    <span className={`status-badge status-${o.payment_status}`}>
                      {o.payment_status}
                    </span>
                  </div>
                </div>
                <div className="row">
                  {auth.role === 'customer' && (
                    <button className="secondary" onClick={() => startTracking(o.id)}>
                      Live Track
                    </button>
                  )}
                  {auth.role === 'restaurant' && o.status === 'ACCEPTED' && (
                    <button onClick={() => api.changeOrderStatus(auth.token, o.id, 'READY')}>
                      Mark READY
                    </button>
                  )}
                </div>
              </div>
            ))}
          </section>
        </div>

        <div className="stack">
          {trackingLog.length > 0 && (
            <section className="card">
              <h2>
                <span className="live-dot" />
                Live SSE Tracking
              </h2>
              <pre className="sse-log">{trackingLog.join('\n')}</pre>
            </section>
          )}

          <section className="card">
            <h2>AI Order Support</h2>
            <div className="stack">
              <input
                placeholder="Ask about your order status, ETA, or delay..."
                value={supportQ}
                onChange={(e) => setSupportQ(e.target.value)}
              />
              <button
                onClick={async () => {
                  const res = await api.askSupport(auth.token, supportQ);
                  setSupportA(res.answer);
                }}
              >
                Ask Support
              </button>
              {supportA && <p className="support-answer">{supportA}</p>}
            </div>
          </section>
        </div>
      </div>
    </div>
  );
}
export default App;
