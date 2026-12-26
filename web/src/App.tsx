import React, { useEffect, useState } from 'react';
import { api, AuthResponse, OfferItem, Order, Restaurant, Role } from './api/client';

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
      setError(e instanceof Error ? e.message : 'Auth failed');
    }
  };

  const startTracking = (orderId: string) => {
    setTrackingLog([`Connecting SSE for order ${orderId}...`]);
    const es = new EventSource(`/api/orders/${orderId}/track`);
    es.onmessage = (ev) => {
      setTrackingLog((prev) => [...prev.slice(-10), ev.data]);
    };
    es.addEventListener('snapshot', (ev) => {
      setTrackingLog((prev) => [...prev.slice(-10), `SNAPSHOT: ${(ev as MessageEvent).data}`]);
    });
    es.addEventListener('location_update', (ev) => {
      setTrackingLog((prev) => [...prev.slice(-10), `LOCATION: ${(ev as MessageEvent).data}`]);
    });
  };

  if (!auth) {
    return (
      <div className="container">
        <h1>DispatchFlow</h1>
        <p className="subtitle">Real-time Food Delivery Dispatch &amp; Live Tracking</p>
        {error && <div className="error">{error}</div>}
        <div className="card">
          <input placeholder="Email" value={email} onChange={(e) => setEmail(e.target.value)} />
          <input
            type="password"
            placeholder="Password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
          <input
            placeholder="Full Name (for register)"
            value={fullName}
            onChange={(e) => setFullName(e.target.value)}
          />
          <select value={role} onChange={(e) => setRole(e.target.value as Role)}>
            <option value="customer">Customer</option>
            <option value="restaurant">Restaurant</option>
            <option value="rider">Rider</option>
          </select>
          <div className="row">
            <button onClick={() => handleAuth(false)}>Login</button>
            <button className="secondary" onClick={() => handleAuth(true)}>
              Register
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="container">
      <header className="row space-between">
        <div>
          <h1>DispatchFlow</h1>
          <span className="badge">{auth.role.toUpperCase()}</span> {auth.email}
        </div>
        <button className="secondary" onClick={() => setAuth(null)}>
          Logout
        </button>
      </header>

      {error && <div className="error">{error}</div>}

      {auth.role === 'customer' && (
        <section className="card">
          <h2>Restaurants</h2>
          {restaurants.map((r) => (
            <div key={r.id} className="row space-between item">
              <span>{r.name}</span>
              <button
                onClick={async () => {
                  const ord = await api.createOrder(auth.token, r.id, r.lat + 0.01, r.lng + 0.01);
                  setOrders((prev) => [ord, ...prev]);
                }}
              >
                Order Signature Meal (₹250)
              </button>
            </div>
          ))}
        </section>
      )}

      {auth.role === 'rider' && riderId && (
        <section className="card">
          <h2>Rider Controls</h2>
          <button
            onClick={() => api.reportRiderLocation(auth.token, riderId, 12.9716, 77.5946)}
          >
            Ping GPS (12.9716, 77.5946)
          </button>
          <h3>Pending Offers ({offers.length})</h3>
          {offers.map((o) => (
            <div key={o.offer_id} className="row space-between item">
              <span>Order {o.order_id.slice(0, 8)}</span>
              <button onClick={() => api.acceptOffer(auth.token, riderId, o.offer_id)}>
                Accept Offer
              </button>
            </div>
          ))}
        </section>
      )}

      <section className="card">
        <h2>Orders ({orders.length})</h2>
        {orders.map((o) => (
          <div key={o.id} className="row space-between item">
            <span>
              <strong>{o.id.slice(0, 8)}</strong> — {o.status} (Payment: {o.payment_status})
            </span>
            <div className="row">
              {auth.role === 'customer' && (
                <button onClick={() => startTracking(o.id)}>Live Track</button>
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

      {trackingLog.length > 0 && (
        <section className="card">
          <h2>Live SSE Tracking</h2>
          <pre>{trackingLog.join('\n')}</pre>
        </section>
      )}

      <section className="card">
        <h2>AI Support</h2>
        <div className="row">
          <input
            placeholder="Ask about your order status or delay..."
            value={supportQ}
            onChange={(e) => setSupportQ(e.target.value)}
          />
          <button
            onClick={async () => {
              const res = await api.askSupport(auth.token, supportQ);
              setSupportA(res.answer);
            }}
          >
            Ask
          </button>
        </div>
        {supportA && <p className="answer">{supportA}</p>}
      </section>
    </div>
  );
}
export default App;
