export type Role = 'customer' | 'restaurant' | 'rider' | 'admin';

export interface AuthResponse {
  token: string;
  user_id: string;
  role: Role;
  email: string;
}

export interface Order {
  id: string;
  customer_id: string;
  restaurant_id: string;
  rider_id: string | null;
  status: string;
  payment_status: string;
  total: number;
  surge_multiplier: number;
  delivery_lat: number;
  delivery_lng: number;
  created_at: string;
}

export interface Restaurant {
  id: string;
  name: string;
  lat: number;
  lng: number;
  is_open: boolean;
}

export interface OfferItem {
  offer_id: string;
  order_id: string;
  status: string;
  score: number;
  expires_at: string;
}

async function request<T>(
  path: string,
  options: RequestInit = {},
  token?: string
): Promise<T> {
  const headers: Record<string, string> = {
    'Content-Type': 'application/json',
    ...(options.headers as Record<string, string>),
  };
  if (token) {
    headers['Authorization'] = `Bearer ${token}`;
  }
  const res = await fetch(path, { ...options, headers });
  if (!res.ok) {
    const err = await res.json().catch(() => ({}));
    throw new Error(err?.error?.message || `HTTP ${res.status}`);
  }
  return res.json();
}

export const api = {
  login: (email: string, password: string) =>
    request<AuthResponse>('/api/auth/login', {
      method: 'POST',
      body: JSON.stringify({ email, password }),
    }),
  register: (email: string, password: string, full_name: string, role: Role) =>
    request<AuthResponse>('/api/auth/register', {
      method: 'POST',
      body: JSON.stringify({ email, password, full_name, role }),
    }),
  listRestaurants: () => request<Restaurant[]>('/api/restaurants'),
  listOrders: (token: string) => request<Order[]>('/api/orders', {}, token),
  createOrder: (
    token: string,
    restaurant_id: string,
    delivery_lat: number,
    delivery_lng: number
  ) =>
    request<Order>(
      '/api/orders',
      {
        method: 'POST',
        headers: { 'Idempotency-Key': `web-${crypto.randomUUID()}` },
        body: JSON.stringify({
          restaurant_id,
          items: [{ name: 'Signature Meal', quantity: 1, price_cents: 25000 }],
          delivery_lat,
          delivery_lng,
        }),
      },
      token
    ),
  changeOrderStatus: (token: string, orderId: string, status: string) =>
    request<Order>(
      `/api/orders/${orderId}/status`,
      { method: 'POST', body: JSON.stringify({ status }) },
      token
    ),
  getRiderProfile: (token: string) =>
    request<{ id: string; capacity: number; active_orders_count: number }>(
      '/api/riders/me',
      {},
      token
    ),
  reportRiderLocation: (token: string, riderId: string, lat: number, lng: number) =>
    request<{ ok: boolean }>(
      `/api/riders/${riderId}/location`,
      { method: 'POST', body: JSON.stringify({ lat, lng }) },
      token
    ),
  listRiderOffers: (token: string, riderId: string) =>
    request<{ offers: OfferItem[] }>(`/api/riders/${riderId}/offers`, {}, token),
  acceptOffer: (token: string, riderId: string, offerId: string) =>
    request<{ order_id: string; status: string }>(
      `/api/riders/${riderId}/offers/${offerId}/accept`,
      { method: 'POST' },
      token
    ),
  askSupport: (token: string, question: string, order_id?: string) =>
    request<{ answer: string; order_id: string | null }>(
      '/api/support/ask',
      { method: 'POST', body: JSON.stringify({ question, order_id }) },
      token
    ),
  adminDelays: (token: string) =>
    request<Array<{ order_id: string; status: string; category: string; explanation: string }>>(
      '/api/admin/delays',
      {},
      token
    ),
  adminSurge: (token: string, multiplier: number) =>
    request<{ surge_multiplier: number }>(
      '/api/admin/surge',
      { method: 'POST', body: JSON.stringify({ multiplier }) },
      token
    ),
};
