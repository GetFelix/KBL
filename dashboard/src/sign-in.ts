// Single sign-on through the tracker (docs/design/sign-in.md). The tracker sends the
// person to their identity provider and back, then keeps the session in an HttpOnly
// cookie this page cannot read. The page trades that cookie at /v1/auth/refresh for
// short-lived tokens it holds in memory only, and trades again before they expire.
// Everything here takes its fetch and timers as arguments so the tests can drive it.
import { validGateway } from './gateway-url.ts';

export type AuthFetch = (url: string, init: { method: string; headers?: Record<string, string>; credentials?: 'same-origin' }) => Promise<{ status: number; json(): Promise<unknown> }>;

export interface Provider {
  name: string;
  label: string;
}

export interface Offer {
  providers: Provider[];
  /** Whether the tracker lets people paste a person token instead. */
  allowTokenPaste: boolean;
}

export interface Signed {
  person: string;
  email: string;
  /** For the tracker's /v1 routes. */
  accessToken: string;
  /** For felix-gateway; null when the tracker has no gateway set up. */
  idToken: string | null;
  expiresIn: number;
  gateway: { url: string; room: string } | null;
}

/** Marks the call as the page's own, which the tracker asks of refresh and sign-out (CSRF). */
const MARK = { 'x-kbl-auth': '1' };

/** What the tracker offers, or null when it has no sign-in set up (or cannot be reached). */
export async function offer(fetch: AuthFetch): Promise<Offer | null> {
  try {
    const res = await fetch('/v1/auth/providers', { method: 'GET', credentials: 'same-origin' });
    if (res.status !== 200) return null;
    const b = (await res.json()) as { providers?: unknown; allow_token_paste?: unknown } | null;
    const providers = (Array.isArray(b?.providers) ? b.providers : []).filter(
      (p): p is Provider => typeof p?.name === 'string' && typeof p?.label === 'string',
    );
    return { providers, allowTokenPaste: b?.allow_token_paste === true };
  } catch {
    return null;
  }
}

/** The tracker's answer to a refresh, or null when it is not one. */
export function parseSigned(body: unknown): Signed | null {
  const b = body as Record<string, unknown> | null;
  if (!b || typeof b.person !== 'string' || typeof b.access_token !== 'string' || typeof b.expires_in !== 'number') return null;
  const g = b.gateway as { url?: unknown; room?: unknown } | null | undefined;
  const url = typeof g?.url === 'string' ? validGateway(g.url) : null;
  return {
    person: b.person,
    email: typeof b.email === 'string' ? b.email : '',
    accessToken: b.access_token,
    idToken: typeof b.id_token === 'string' ? b.id_token : null,
    expiresIn: b.expires_in,
    gateway: url && typeof g?.room === 'string' ? { url, room: g.room } : null,
  };
}

/** `signed-out` when the tracker holds no session for this browser; `failed` when it could not be asked. */
export async function refresh(fetch: AuthFetch): Promise<Signed | 'signed-out' | 'failed'> {
  try {
    const res = await fetch('/v1/auth/refresh', { method: 'POST', headers: MARK, credentials: 'same-origin' });
    if (res.status === 401) return 'signed-out';
    if (res.status !== 200) return 'failed';
    return parseSigned(await res.json()) ?? 'failed';
  } catch {
    return 'failed';
  }
}

export async function logout(fetch: AuthFetch): Promise<boolean> {
  try {
    const res = await fetch('/v1/auth/logout', { method: 'POST', headers: MARK, credentials: 'same-origin' });
    return res.status === 200;
  } catch {
    return false;
  }
}

/** Where a provider's button goes. The tracker comes back to `back`, a path on this page. */
export function loginUrl(provider: string, back: string): string {
  return `/v1/auth/login/${encodeURIComponent(provider)}?return=${encodeURIComponent(back)}`;
}

/** What a person reads for the tracker's `sign_in_error` codes. */
export const SIGN_IN_ERROR: Record<string, string> = {
  provider: 'That sign-in provider is not set up on this tracker.',
  state: 'The sign-in took too long or was opened twice. Try again.',
  idp: 'The identity provider refused the sign-in.',
  token: 'The identity provider’s answer could not be checked. Try again, or ask whoever runs the tracker.',
  unverified: 'Your identity provider has not verified your email address.',
  domain: 'Your email address is not from a domain this tracker allows.',
  unknown_person: 'Your email address is not on this tracker’s team list. Ask whoever runs the tracker to add it.',
  busy: 'Too many sign-ins at once. Try again in a minute.',
  cancelled: 'Sign-in was cancelled.',
};

/** The sign-in error in the address, and the address without it. */
export function takeError(search: string): { message: string | null; search: string } {
  const q = new URLSearchParams(search);
  const code = q.get('sign_in_error');
  if (code === null) return { message: null, search };
  q.delete('sign_in_error');
  return { message: SIGN_IN_ERROR[code] ?? 'Sign-in failed.', search: q.size ? `?${q}` : '' };
}

/** When to trade for new tokens: a minute before they expire, and never sooner than ten seconds. */
export function renewIn(expiresIn: number): number {
  const lead = Math.min(60, expiresIn / 4);
  return Math.max(10, expiresIn - lead) * 1000;
}

export interface Timers {
  set(fn: () => void, ms: number): unknown;
  clear(handle: unknown): void;
}

/**
 * Holds the signed-in session and renews it before it expires. `onChange` hears every new
 * session, and null once the tracker ends it. A failed renewal (the tracker down) tries
 * again after a short wait while the old tokens may still be good.
 */
export class Keeper {
  private session: Signed | null = null;
  private timer: unknown = null;
  private inflight: Promise<Signed | null> | null = null;
  private readonly fetch: AuthFetch;
  private readonly timers: Timers;
  private readonly onChange: (s: Signed | null) => void;
  private readonly retryMs: number;

  constructor(fetch: AuthFetch, timers: Timers, onChange: (s: Signed | null) => void, retryMs = 15_000) {
    this.fetch = fetch;
    this.timers = timers;
    this.onChange = onChange;
    this.retryMs = retryMs;
  }

  get current(): Signed | null {
    return this.session;
  }

  /** Trades the cookie now; several callers at once share one request. */
  renew(): Promise<Signed | null> {
    this.inflight ??= this.trade().finally(() => (this.inflight = null));
    return this.inflight;
  }

  private async trade(): Promise<Signed | null> {
    const r = await refresh(this.fetch);
    if (r === 'failed') {
      this.schedule(this.retryMs);
      return this.session;
    }
    if (r === 'signed-out') {
      this.drop();
      return null;
    }
    this.session = r;
    this.schedule(renewIn(r.expiresIn));
    this.onChange(r);
    return r;
  }

  async signOut(): Promise<void> {
    await logout(this.fetch);
    this.drop();
  }

  private drop() {
    if (this.timer !== null) this.timers.clear(this.timer);
    this.timer = null;
    const had = this.session !== null;
    this.session = null;
    if (had) this.onChange(null);
  }

  private schedule(ms: number) {
    if (this.timer !== null) this.timers.clear(this.timer);
    this.timer = this.timers.set(() => {
      this.timer = null;
      void this.renew();
    }, ms);
  }
}
