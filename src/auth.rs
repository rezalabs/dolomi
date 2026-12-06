use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use argon2::password_hash::phc::PasswordHash;
use argon2::{Algorithm, Argon2, Params, PasswordHasher, PasswordVerifier, Version};
use axum::http::HeaderMap;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, KeyInit, Mac};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::config::{AuthProvider, Config};

type HmacSha256 = Hmac<Sha256>;

/// Name of the cookie that carries a signed session token.
pub const SESSION_COOKIE: &str = "dolomi_session";

/// Name of the double-submit cookie paired with [`CSRF_HEADER`].
pub const CSRF_COOKIE: &str = "dolomi_csrf";

/// Request header that must repeat the value of the [`CSRF_COOKIE`] cookie on
/// every state-changing request.
pub const CSRF_HEADER: &str = "x-csrf-token";

/// Request header carrying the shared secret that proves a request came
/// through the trusted forward proxy in `proxy` mode.
pub const PROXY_SECRET_HEADER: &str = "x-dolomi-proxy-secret";

/// Entropy, in bytes, of a CSRF token.
const CSRF_TOKEN_BYTES: usize = 32;

/// Failures allowed before the login throttle starts blocking a client.
const LOGIN_FREE_FAILURES: u32 = 4;
/// The first escalation delay applied on the failure after the free window.
const LOGIN_BASE_LOCK: Duration = Duration::from_secs(30);
/// Upper bound for an escalated login lockout.
const LOGIN_MAX_LOCK: Duration = Duration::from_secs(15 * 60);
/// How long an idle throttle entry is retained before pruning.
const LOGIN_ENTRY_TTL: Duration = Duration::from_secs(60 * 60);
/// Soft cap on tracked clients, so the throttle map cannot grow without bound.
const LOGIN_ENTRY_LIMIT: usize = 4096;
/// Concurrent password verifications allowed across all clients. Argon2 is
/// deliberately expensive, so a small bound keeps a burst from exhausting
/// memory and CPU.
const MAX_CONCURRENT_VERIFICATIONS: usize = 2;
/// Rolling window over which global failures are counted.
const GLOBAL_FAILURE_WINDOW: Duration = Duration::from_secs(60);
/// Failed verifications across all clients allowed within the window before
/// logins pause. This is the address-independent brake that source-address
/// rotation cannot reset.
const GLOBAL_FAILURE_LIMIT: usize = 30;
/// How long logins pause once the global failure limit is exceeded.
const GLOBAL_LOCK: Duration = Duration::from_secs(60);
/// Upper bound on tracked revoked sessions, so a stream of logins cannot grow
/// memory without bound.
const MAX_REVOKED_SESSIONS: usize = 4096;

/// What the interface needs to know about the current visitor.
#[derive(Debug, Clone, Serialize)]
pub struct AuthStatus {
    pub provider: &'static str,
    pub authenticated: bool,
    pub user: Option<String>,
    pub logout_url: Option<String>,
    pub login_required: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct SessionPayload {
    exp: u64,
    nonce: String,
}

/// Per-client login throttle. Failures up to a free allowance cost nothing;
/// each failure beyond it doubles the lockout, capped at [`LOGIN_MAX_LOCK`].
/// Entries are pruned once the map reaches [`LOGIN_ENTRY_LIMIT`], so a flood
/// of source addresses cannot grow memory without bound.
#[derive(Debug)]
struct LoginThrottle {
    entries: Mutex<HashMap<String, LoginAttempt>>,
    global: Mutex<GlobalFailures>,
}

#[derive(Debug)]
struct LoginAttempt {
    failures: u32,
    blocked_until: Option<Instant>,
    last_seen: Instant,
}

/// Address-independent failure window, so a source-address rotation cannot
/// reset the throttle.
#[derive(Debug, Default)]
struct GlobalFailures {
    recent: VecDeque<Instant>,
    blocked_until: Option<Instant>,
}

impl LoginThrottle {
    fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            global: Mutex::new(GlobalFailures::default()),
        }
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, LoginAttempt>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn global(&self) -> std::sync::MutexGuard<'_, GlobalFailures> {
        self.global
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Reserve a login attempt for `key`. The failure counter is incremented
    /// before the password is verified, so concurrent attempts cannot all pass
    /// the free window. A zero result means the attempt may proceed; a nonzero
    /// result is the lockout that remains.
    fn reserve(&self, key: &str) -> Duration {
        let now = Instant::now();
        {
            let global = self.global();
            if let Some(remaining) = global_remaining(&global, now) {
                return remaining;
            }
        }
        let mut entries = self.entries();
        Self::evict(&mut entries, now);
        let entry = entries
            .entry(key.to_string())
            .or_insert_with(|| LoginAttempt {
                failures: 0,
                blocked_until: None,
                last_seen: now,
            });
        if let Some(until) = entry.blocked_until
            && until > now
        {
            entry.last_seen = now;
            return until - now;
        }
        entry.failures = entry.failures.saturating_add(1);
        entry.last_seen = now;
        if entry.failures <= LOGIN_FREE_FAILURES {
            return Duration::ZERO;
        }
        let escalation = entry.failures - LOGIN_FREE_FAILURES - 1;
        let delay = escalated_lock(escalation);
        entry.blocked_until = Some(now + delay);
        delay
    }

    /// Record a failed verification in the address-independent window and
    /// return the global lockout that applies now.
    fn record_global_failure(&self) -> Duration {
        let now = Instant::now();
        let mut global = self.global();
        while let Some(front) = global.recent.front() {
            if now.duration_since(*front) > GLOBAL_FAILURE_WINDOW {
                global.recent.pop_front();
            } else {
                break;
            }
        }
        global.recent.push_back(now);
        if global.recent.len() > GLOBAL_FAILURE_LIMIT {
            global.blocked_until = Some(now + GLOBAL_LOCK);
            return GLOBAL_LOCK;
        }
        Duration::ZERO
    }

    /// Clear a client's failures and the global window after a successful login.
    fn record_success(&self, key: &str) {
        self.entries().remove(key);
        let mut global = self.global();
        global.recent.clear();
        global.blocked_until = None;
    }

    /// Bound the per-client map. Stale entries are dropped first; if that is
    /// not enough, the least recently seen client is evicted so a flood of
    /// unique keys cannot grow memory without bound.
    fn evict(entries: &mut HashMap<String, LoginAttempt>, now: Instant) {
        if entries.len() >= LOGIN_ENTRY_LIMIT {
            entries.retain(|_, entry| {
                now.duration_since(entry.last_seen) < LOGIN_ENTRY_TTL
                    && entry.blocked_until.is_none_or(|until| until > now)
            });
        }
        while entries.len() >= LOGIN_ENTRY_LIMIT {
            let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_seen)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            entries.remove(&oldest);
        }
    }
}

/// How long the global failure window still blocks new attempts.
fn global_remaining(global: &GlobalFailures, now: Instant) -> Option<Duration> {
    global
        .blocked_until
        .filter(|until| *until > now)
        .map(|until| until - now)
}

/// Exponential backoff for the nth escalated failure, capped.
fn escalated_lock(escalation: u32) -> Duration {
    let shift = escalation.min(8);
    let seconds = LOGIN_BASE_LOCK.as_secs().saturating_mul(1u64 << shift);
    Duration::from_secs(seconds.min(LOGIN_MAX_LOCK.as_secs()))
}

/// The password hasher used for the shared login password. `Params::DEFAULT`
/// is Argon2id with 19 MiB of memory, two iterations, and one lane, so the
/// parameters are pinned in code rather than inherited from a future default.
fn password_hasher() -> Argon2<'static> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::DEFAULT)
}

/// Decides who may read logs, for the three supported modes.
pub struct AuthService {
    provider: AuthProvider,
    password_hash: Option<String>,
    secret: Vec<u8>,
    ttl_secs: u64,
    proxy_header: String,
    proxy_logout_url: Option<String>,
    proxy_secret: Option<String>,
    login_throttle: LoginThrottle,
    login_slots: Arc<Semaphore>,
    revoked: Mutex<HashMap<String, u64>>,
}

/// Render the service state without its credentials. `Debug` is what a
/// diagnostic prints, so the password hash, the session-signing key, and the
/// proxy secret are reported as configured flags rather than values.
impl std::fmt::Debug for AuthService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AuthService")
            .field("provider", &self.provider)
            .field("password_configured", &self.password_hash.is_some())
            .field("session_key_bytes", &self.secret.len())
            .field("ttl_secs", &self.ttl_secs)
            .field("proxy_header", &self.proxy_header)
            .field("proxy_logout_url", &self.proxy_logout_url)
            .field("proxy_secret_configured", &self.proxy_secret.is_some())
            .finish()
    }
}

impl AuthService {
    pub fn new(config: &Config) -> anyhow::Result<Self> {
        let provider = config.auth_provider;

        // Reject an unusable security configuration before spending work on
        // password hashing.
        config.validate_session_secret()?;
        config.validate_proxy_logout_url()?;
        if provider == AuthProvider::Proxy {
            config.validate_proxy_header()?;
        }

        let password_hash = if provider == AuthProvider::Simple {
            let password = config.resolve_password()?;
            let hash = password_hasher()
                .hash_password(password.as_bytes())
                .map_err(|error| {
                    anyhow::anyhow!("could not hash the authentication password: {error}")
                })?;
            Some(hash.to_string())
        } else {
            None
        };

        let secret = match config.resolve_session_secret()? {
            Some(secret) => secret.into_bytes(),
            None => {
                let mut generated = vec![0u8; 32];
                rand::rng().fill(&mut generated[..]);
                generated
            }
        };

        let proxy_secret = if provider == AuthProvider::Proxy {
            config.validate_proxy_secret()?;
            config.resolve_proxy_secret()?
        } else {
            None
        };

        Ok(Self {
            provider,
            password_hash,
            secret,
            ttl_secs: config.auth_ttl_hours.saturating_mul(3600).max(60),
            // Validation trims both values before accepting them, so the service
            // must use the same trimmed form. An untrimmed header name never
            // matches a request header, which would reject every proxy request.
            proxy_header: config.auth_proxy_header.trim().to_string(),
            proxy_logout_url: config
                .auth_proxy_logout_url
                .as_deref()
                .map(|url| url.trim().to_string()),
            proxy_secret,
            login_throttle: LoginThrottle::new(),
            login_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_VERIFICATIONS)),
            revoked: Mutex::new(HashMap::new()),
        })
    }

    pub fn provider_name(&self) -> &'static str {
        match self.provider {
            AuthProvider::None => "none",
            AuthProvider::Simple => "simple",
            AuthProvider::Proxy => "proxy",
        }
    }

    /// Whether a password login endpoint is meaningful for this mode.
    pub fn supports_login(&self) -> bool {
        self.provider == AuthProvider::Simple
    }

    /// Verify a submitted password against the stored hash.
    pub fn verify_password(&self, password: &str) -> bool {
        let Some(stored) = &self.password_hash else {
            return false;
        };
        match PasswordHash::new(stored) {
            Ok(parsed) => password_hasher()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok(),
            Err(_) => false,
        }
    }

    /// Reserve a login attempt for `key`, returning the lockout that applies
    /// now. A zero result means the caller may verify a password.
    pub fn reserve_login(&self, key: &str) -> Duration {
        self.login_throttle.reserve(key)
    }

    /// Take a password-verification slot. The permit must be held until the
    /// verification finishes. Returns `None` when the maximum number of
    /// concurrent verifications is already running, so a burst cannot pile up
    /// unbounded Argon2 work.
    pub fn try_acquire_login_slot(&self) -> Option<OwnedSemaphorePermit> {
        Arc::clone(&self.login_slots).try_acquire_owned().ok()
    }

    /// Record a failed verification in the address-independent window.
    pub fn record_global_failure(&self) -> Duration {
        self.login_throttle.record_global_failure()
    }

    /// Clear the failure history for a client after a successful login.
    pub fn record_login_success(&self, key: &str) {
        self.login_throttle.record_success(key);
    }

    /// Mint a signed, expiring session token.
    pub fn issue_token(&self) -> String {
        let now = now_secs();
        let payload = SessionPayload {
            exp: now.saturating_add(self.ttl_secs),
            nonce: format!(
                "{:016x}{:016x}",
                rand::random::<u64>(),
                rand::random::<u64>()
            ),
        };
        let encoded =
            BASE64_URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap_or_default());
        let signature = self.sign(encoded.as_bytes());
        format!("{encoded}.{signature}")
    }

    /// Build the session cookie for a freshly issued token.
    pub fn session_cookie(&self, token: String, secure: bool) -> Cookie<'static> {
        let mut cookie = Cookie::new(SESSION_COOKIE, token);
        cookie.set_http_only(true);
        cookie.set_same_site(SameSite::Lax);
        cookie.set_path("/");
        cookie.set_secure(secure);
        cookie.set_max_age(time::Duration::seconds(
            i64::try_from(self.ttl_secs).unwrap_or(i64::MAX),
        ));
        cookie
    }

    /// Build the cookie that clears an existing session. The path must match
    /// the one the session cookie was set with, or the browser keeps it.
    pub fn clearing_cookie() -> Cookie<'static> {
        let mut cookie = Cookie::new(SESSION_COOKIE, "");
        cookie.set_http_only(true);
        cookie.set_same_site(SameSite::Lax);
        cookie.set_path("/");
        cookie
    }

    pub fn status(&self, jar: &CookieJar, headers: &HeaderMap) -> AuthStatus {
        match self.provider {
            AuthProvider::None => AuthStatus {
                provider: "none",
                authenticated: true,
                user: None,
                logout_url: None,
                login_required: false,
            },
            AuthProvider::Simple => {
                let authenticated = self.session_valid(jar);
                AuthStatus {
                    provider: "simple",
                    authenticated,
                    user: None,
                    logout_url: None,
                    login_required: !authenticated,
                }
            }
            AuthProvider::Proxy => {
                let user = self
                    .proxy_user(headers)
                    .filter(|_| self.proxy_secret_valid(headers));
                AuthStatus {
                    provider: "proxy",
                    authenticated: user.is_some(),
                    user,
                    logout_url: self.proxy_logout_url.clone(),
                    login_required: false,
                }
            }
        }
    }

    /// Whether the request carries proof of identity for the active mode.
    pub fn is_authenticated(&self, jar: &CookieJar, headers: &HeaderMap) -> bool {
        match self.provider {
            AuthProvider::None => true,
            AuthProvider::Simple => self.session_valid(jar),
            AuthProvider::Proxy => {
                self.proxy_user(headers).is_some() && self.proxy_secret_valid(headers)
            }
        }
    }

    fn session_valid(&self, jar: &CookieJar) -> bool {
        jar.get(SESSION_COOKIE)
            .is_some_and(|cookie| self.token_valid(cookie.value()))
    }

    fn proxy_user(&self, headers: &HeaderMap) -> Option<String> {
        headers
            .get(self.proxy_header.as_str())
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|user| !user.is_empty())
            .map(str::to_string)
    }

    /// Whether the request carries the shared proxy secret. The comparison is
    /// constant time so the secret cannot be recovered byte by byte.
    fn proxy_secret_valid(&self, headers: &HeaderMap) -> bool {
        let Some(expected) = self.proxy_secret.as_deref() else {
            return false;
        };
        let Some(provided) = headers
            .get(PROXY_SECRET_HEADER)
            .and_then(|value| value.to_str().ok())
        else {
            return false;
        };
        constant_time_eq(expected.as_bytes(), provided.as_bytes())
    }

    fn token_valid(&self, token: &str) -> bool {
        let Some(payload) = self.parse_token(token) else {
            return false;
        };
        payload.exp > now_secs() && !self.is_revoked(&payload.nonce)
    }

    /// Verify a token's signature and return its payload. A forged or
    /// malformed token yields `None`.
    fn parse_token(&self, token: &str) -> Option<SessionPayload> {
        let (encoded, signature) = token.split_once('.')?;
        let signature = BASE64_URL_SAFE_NO_PAD.decode(signature).ok()?;
        let mut mac = self.mac();
        mac.update(encoded.as_bytes());
        mac.verify_slice(&signature).ok()?;
        let payload = BASE64_URL_SAFE_NO_PAD.decode(encoded).ok()?;
        serde_json::from_slice::<SessionPayload>(&payload).ok()
    }

    /// Whether a token nonce has been revoked by a logout.
    fn is_revoked(&self, nonce: &str) -> bool {
        self.revoked().contains_key(nonce)
    }

    /// Revoke the session carried by a signed token so it cannot be replayed.
    /// A forged or malformed token is ignored, so revocation cannot be abused
    /// to grow the set.
    pub fn revoke_token(&self, token: &str) {
        let Some(payload) = self.parse_token(token) else {
            return;
        };
        let now = now_secs();
        let mut revoked = self.revoked();
        revoked.retain(|_, expires| *expires > now);
        while revoked.len() >= MAX_REVOKED_SESSIONS {
            let Some(soonest) = revoked
                .iter()
                .min_by_key(|(_, expires)| **expires)
                .map(|(nonce, _)| nonce.clone())
            else {
                break;
            };
            revoked.remove(&soonest);
        }
        revoked.insert(payload.nonce, payload.exp);
    }

    fn revoked(&self) -> std::sync::MutexGuard<'_, HashMap<String, u64>> {
        self.revoked
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn sign(&self, data: &[u8]) -> String {
        let mut mac = self.mac();
        mac.update(data);
        BASE64_URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
    }

    fn mac(&self) -> HmacSha256 {
        // HMAC accepts a key of any length, so this cannot fail.
        HmacSha256::new_from_slice(&self.secret).expect("HMAC accepts a key of any length")
    }
}

/// A fresh random CSRF token, base64url encoded without padding.
pub fn new_csrf_token() -> String {
    let mut bytes = [0u8; CSRF_TOKEN_BYTES];
    rand::rng().fill(&mut bytes[..]);
    BASE64_URL_SAFE_NO_PAD.encode(bytes)
}

/// Build the double-submit CSRF cookie. It is deliberately readable by
/// JavaScript, so it is not `HttpOnly`; the session cookie remains `HttpOnly`.
pub fn csrf_cookie(token: String, secure: bool) -> Cookie<'static> {
    let mut cookie = Cookie::new(CSRF_COOKIE, token);
    cookie.set_http_only(false);
    cookie.set_same_site(SameSite::Lax);
    cookie.set_path("/");
    cookie.set_secure(secure);
    cookie
}

/// Add a CSRF cookie when the request does not already carry a non-empty one.
pub fn ensure_csrf_cookie(jar: CookieJar, secure: bool) -> CookieJar {
    let present = jar
        .get(CSRF_COOKIE)
        .is_some_and(|cookie| !cookie.value().is_empty());
    if present {
        jar
    } else {
        jar.add(csrf_cookie(new_csrf_token(), secure))
    }
}

/// Whether a state-changing request repeats the CSRF cookie in the CSRF
/// header. Comparison is constant time so a mismatched token cannot be
/// recovered byte by byte through response timing.
pub fn csrf_matches(jar: &CookieJar, headers: &HeaderMap) -> bool {
    let Some(cookie) = jar.get(CSRF_COOKIE) else {
        return false;
    };
    let Some(header) = headers
        .get(CSRF_HEADER)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    !cookie.value().is_empty() && constant_time_eq(cookie.value().as_bytes(), header.as_bytes())
}

/// Compare two byte slices without short-circuiting on the first difference.
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        difference |= a ^ b;
    }
    difference == 0
}

/// Whether a request arrived over HTTPS, taking a terminating proxy into
/// account. Used to decide the `Secure` flag on the session cookie.
pub fn request_is_secure(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .split(',')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("https")
        })
        .unwrap_or(false)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn service(provider: AuthProvider) -> AuthService {
        AuthService {
            provider,
            password_hash: Some(
                password_hasher()
                    .hash_password(b"hunter2")
                    .expect("hash")
                    .to_string(),
            ),
            secret: b"0123456789abcdef0123456789abcdef".to_vec(),
            ttl_secs: 60,
            proxy_header: "Remote-User".into(),
            proxy_logout_url: None,
            proxy_secret: Some("proxy-secret-value".into()),
            login_throttle: LoginThrottle::new(),
            login_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_VERIFICATIONS)),
            revoked: Mutex::new(HashMap::new()),
        }
    }

    #[test]
    fn password_verification_accepts_and_rejects() {
        let auth = service(AuthProvider::Simple);
        assert!(auth.verify_password("hunter2"));
        assert!(!auth.verify_password("wrong"));
    }

    #[test]
    fn issued_tokens_verify_and_tampering_is_rejected() {
        let auth = service(AuthProvider::Simple);
        let token = auth.issue_token();
        assert!(auth.token_valid(&token));
        assert!(!auth.token_valid(&format!("{token}x")));
        let (payload, signature) = token.split_once('.').expect("two parts");
        assert!(!auth.token_valid(&format!("{payload}x.{signature}")));
        assert!(!auth.token_valid("not-a-token"));
    }

    #[test]
    fn a_revoked_token_is_rejected() {
        let auth = service(AuthProvider::Simple);
        let token = auth.issue_token();
        assert!(auth.token_valid(&token));
        auth.revoke_token(&token);
        assert!(!auth.token_valid(&token));
    }

    #[test]
    fn revoking_a_forged_token_is_ignored() {
        let auth = service(AuthProvider::Simple);
        let token = auth.issue_token();
        auth.revoke_token("not-a-token");
        auth.revoke_token("AAAA.BBBB");
        assert!(auth.token_valid(&token));
    }

    #[test]
    fn revoking_one_token_leaves_another_valid() {
        let auth = service(AuthProvider::Simple);
        let first = auth.issue_token();
        let second = auth.issue_token();
        auth.revoke_token(&first);
        assert!(!auth.token_valid(&first));
        assert!(auth.token_valid(&second));
    }

    #[test]
    fn the_revocation_set_stays_bounded() {
        let auth = service(AuthProvider::Simple);
        for _ in 0..MAX_REVOKED_SESSIONS + 10 {
            let token = auth.issue_token();
            auth.revoke_token(&token);
        }
        assert!(auth.revoked().len() <= MAX_REVOKED_SESSIONS);
    }

    #[test]
    fn expired_tokens_are_rejected() {
        let mut auth = service(AuthProvider::Simple);
        auth.ttl_secs = 0;
        let payload = SessionPayload {
            exp: now_secs().saturating_sub(10),
            nonce: "x".into(),
        };
        let encoded = BASE64_URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).expect("json"));
        let signature = auth.sign(encoded.as_bytes());
        assert!(!auth.token_valid(&format!("{encoded}.{signature}")));
    }

    #[test]
    fn none_provider_authenticates_everyone() {
        let auth = service(AuthProvider::None);
        assert!(auth.is_authenticated(&CookieJar::new(), &HeaderMap::new()));
    }

    #[test]
    fn proxy_provider_requires_the_identity_header_and_the_secret() {
        let auth = service(AuthProvider::Proxy);
        let jar = CookieJar::new();
        let mut headers = HeaderMap::new();
        assert!(!auth.is_authenticated(&jar, &headers));
        headers.insert("remote-user", "ada".parse().expect("header value"));
        assert!(!auth.is_authenticated(&jar, &headers));
        headers.insert(
            PROXY_SECRET_HEADER,
            "proxy-secret-value".parse().expect("header value"),
        );
        assert!(auth.is_authenticated(&jar, &headers));
        assert_eq!(auth.status(&jar, &headers).user.as_deref(), Some("ada"));
    }

    #[test]
    fn the_proxy_provider_rejects_a_missing_or_wrong_secret() {
        let auth = service(AuthProvider::Proxy);
        let mut headers = HeaderMap::new();
        headers.insert("remote-user", "ada".parse().expect("header value"));
        assert!(!auth.is_authenticated(&CookieJar::new(), &headers));
        headers.insert(
            PROXY_SECRET_HEADER,
            "wrong-secret-value".parse().expect("header value"),
        );
        assert!(!auth.is_authenticated(&CookieJar::new(), &headers));
        let status = auth.status(&CookieJar::new(), &headers);
        assert!(!status.authenticated);
        assert!(status.user.is_none());
    }

    #[test]
    fn forwarded_proto_detects_https() {
        let mut headers = HeaderMap::new();
        assert!(!request_is_secure(&headers));
        headers.insert("x-forwarded-proto", "https".parse().expect("value"));
        assert!(request_is_secure(&headers));
        headers.insert("x-forwarded-proto", "https,http".parse().expect("value"));
        assert!(request_is_secure(&headers));
    }

    fn config_with_password() -> Config {
        Config {
            host: "127.0.0.1".into(),
            port: 8080,
            docker_host: None,
            docker_timeout: 30,
            log_level: "info".into(),
            static_dir: None,
            auth_provider: AuthProvider::Simple,
            allow_unauthenticated: false,
            auth_password: Some("hunter2-hunter2".into()),
            auth_password_file: None,
            session_secret: Some("0123456789abcdef0123456789abcdef".into()),
            auth_ttl_hours: 1,
            auth_proxy_header: "Remote-User".into(),
            auth_proxy_logout_url: None,
            auth_proxy_secret: None,
            auth_proxy_secret_file: None,
            session_secret_file: None,
            allowed_hosts: Vec::new(),
            healthcheck: false,
        }
    }

    #[test]
    fn debug_output_never_prints_a_credential() {
        let auth = service(AuthProvider::Simple);
        let rendered = format!("{auth:?}");
        assert!(!rendered.contains("proxy-secret-value"), "{rendered}");
        assert!(!rendered.contains("$argon2"), "{rendered}");
        assert!(!rendered.contains("0123456789abcdef"), "{rendered}");
        assert!(rendered.contains("provider: Simple"), "{rendered}");
        assert!(rendered.contains("password_configured: true"), "{rendered}");
        assert!(
            rendered.contains("proxy_secret_configured: true"),
            "{rendered}"
        );
    }

    #[test]
    fn each_provider_reports_its_name_and_login_support() {
        assert_eq!(service(AuthProvider::None).provider_name(), "none");
        assert!(!service(AuthProvider::None).supports_login());
        assert_eq!(service(AuthProvider::Simple).provider_name(), "simple");
        assert!(service(AuthProvider::Simple).supports_login());
        assert_eq!(service(AuthProvider::Proxy).provider_name(), "proxy");
        assert!(!service(AuthProvider::Proxy).supports_login());
    }

    #[test]
    fn a_password_service_verifies_the_configured_password() {
        let auth = AuthService::new(&config_with_password()).expect("service");
        assert!(auth.verify_password("hunter2-hunter2"));
        assert!(!auth.verify_password("wrong"));
    }

    /// A secret file in the system temp directory, removed when dropped.
    struct TempSecret {
        path: PathBuf,
    }

    impl TempSecret {
        fn with_contents(label: &str, contents: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("dolomi-auth-{label}-{}.txt", std::process::id()));
            std::fs::write(&path, contents).expect("write secret file");
            Self { path }
        }
    }

    impl Drop for TempSecret {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    #[test]
    fn a_service_reads_the_session_secret_from_a_file() {
        let file = TempSecret::with_contents("session", "0123456789abcdef0123456789abcdef\r\n");
        let mut config = config_with_password();
        config.session_secret = None;
        config.session_secret_file = Some(file.path.clone());
        let auth = AuthService::new(&config).expect("service");
        assert_eq!(auth.secret, b"0123456789abcdef0123456789abcdef".to_vec());
    }

    #[test]
    fn a_service_reads_the_proxy_secret_from_a_file() {
        let file = TempSecret::with_contents("proxy", "proxy-secret-from-file\n");
        let mut config = config_with_password();
        config.auth_provider = AuthProvider::Proxy;
        config.auth_proxy_secret = None;
        config.auth_proxy_secret_file = Some(file.path.clone());
        let auth = AuthService::new(&config).expect("service");
        assert_eq!(auth.proxy_secret.as_deref(), Some("proxy-secret-from-file"));
    }

    #[test]
    fn a_password_service_cannot_be_built_without_a_password() {
        let mut config = config_with_password();
        config.auth_password = None;
        assert!(AuthService::new(&config).is_err());
    }

    #[test]
    fn a_configured_secret_makes_tokens_verifiable_across_instances() {
        let issuer = AuthService::new(&config_with_password()).expect("issuer");
        let verifier = AuthService::new(&config_with_password()).expect("verifier");
        assert!(verifier.token_valid(&issuer.issue_token()));
    }

    #[test]
    fn a_different_secret_rejects_another_instances_token() {
        let mut other = config_with_password();
        other.session_secret = Some("abcdef0123456789abcdef0123456789".into());
        let issuer = AuthService::new(&config_with_password()).expect("issuer");
        let verifier = AuthService::new(&other).expect("verifier");
        assert!(!verifier.token_valid(&issuer.issue_token()));
    }

    #[test]
    fn the_session_ttl_is_clamped_to_at_least_one_minute() {
        let mut config = config_with_password();
        config.auth_ttl_hours = 0;
        let auth = AuthService::new(&config).expect("service");
        let cookie = auth.session_cookie("token".into(), false);
        assert_eq!(cookie.max_age(), Some(time::Duration::seconds(60)));
    }

    #[test]
    fn the_session_ttl_reflects_the_configured_hours() {
        let mut config = config_with_password();
        config.auth_ttl_hours = 2;
        let auth = AuthService::new(&config).expect("service");
        let cookie = auth.session_cookie("token".into(), false);
        assert_eq!(cookie.max_age(), Some(time::Duration::seconds(7_200)));
    }

    #[test]
    fn password_verification_fails_without_a_configured_password() {
        let mut auth = service(AuthProvider::Proxy);
        auth.password_hash = None;
        assert!(!auth.verify_password("hunter2"));
        assert!(!auth.verify_password(""));
    }

    #[test]
    fn password_verification_fails_for_a_malformed_stored_hash() {
        let mut auth = service(AuthProvider::Simple);
        auth.password_hash = Some("not-a-valid-phc-hash".into());
        assert!(!auth.verify_password("hunter2"));
    }

    #[test]
    fn an_issued_token_carries_an_expiry_and_a_hex_nonce() {
        let auth = service(AuthProvider::Simple);
        let token = auth.issue_token();
        let (encoded, signature) = token.split_once('.').expect("two parts");
        assert!(!signature.is_empty());
        let decoded = BASE64_URL_SAFE_NO_PAD
            .decode(encoded)
            .expect("base64 payload");
        let payload: SessionPayload = serde_json::from_slice(&decoded).expect("json payload");
        assert!(payload.exp >= now_secs() + 59);
        assert!(payload.exp <= now_secs() + 61);
        assert_eq!(payload.nonce.len(), 32);
        assert!(payload.nonce.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn a_session_cookie_carrying_a_valid_token_authenticates_the_request() {
        let auth = service(AuthProvider::Simple);
        let token = auth.issue_token();
        let jar = CookieJar::new().add(Cookie::new(SESSION_COOKIE, token));
        assert!(auth.is_authenticated(&jar, &HeaderMap::new()));
        let status = auth.status(&jar, &HeaderMap::new());
        assert!(status.authenticated);
        assert!(!status.login_required);
    }

    #[test]
    fn a_session_cookie_with_a_forged_token_is_not_authenticated() {
        let auth = service(AuthProvider::Simple);
        let jar = CookieJar::new().add(Cookie::new(SESSION_COOKIE, "forged"));
        assert!(!auth.is_authenticated(&jar, &HeaderMap::new()));
        let status = auth.status(&jar, &HeaderMap::new());
        assert!(!status.authenticated);
        assert!(status.login_required);
    }

    #[test]
    fn the_none_provider_reports_an_authenticated_anonymous_session() {
        let status = service(AuthProvider::None).status(&CookieJar::new(), &HeaderMap::new());
        assert_eq!(status.provider, "none");
        assert!(status.authenticated);
        assert!(status.user.is_none());
        assert!(status.logout_url.is_none());
        assert!(!status.login_required);
    }

    #[test]
    fn the_simple_provider_requires_login_without_a_session_cookie() {
        let status = service(AuthProvider::Simple).status(&CookieJar::new(), &HeaderMap::new());
        assert_eq!(status.provider, "simple");
        assert!(!status.authenticated);
        assert!(status.login_required);
        assert!(status.user.is_none());
    }

    #[test]
    fn the_proxy_provider_reports_the_trimmed_user_and_logout_url() {
        let mut auth = service(AuthProvider::Proxy);
        auth.proxy_logout_url = Some("https://auth.example/logout".into());
        let mut headers = HeaderMap::new();
        headers.insert("remote-user", " ada ".parse().expect("header value"));
        headers.insert(
            PROXY_SECRET_HEADER,
            "proxy-secret-value".parse().expect("header value"),
        );
        let status = auth.status(&CookieJar::new(), &headers);
        assert_eq!(status.provider, "proxy");
        assert!(status.authenticated);
        assert_eq!(status.user.as_deref(), Some("ada"));
        assert_eq!(
            status.logout_url.as_deref(),
            Some("https://auth.example/logout")
        );
        assert!(!status.login_required);
    }

    #[test]
    fn the_proxy_provider_rejects_a_blank_user_header() {
        let auth = service(AuthProvider::Proxy);
        let mut headers = HeaderMap::new();
        headers.insert("remote-user", "   ".parse().expect("header value"));
        headers.insert(
            PROXY_SECRET_HEADER,
            "proxy-secret-value".parse().expect("header value"),
        );
        assert!(!auth.is_authenticated(&CookieJar::new(), &headers));
        let status = auth.status(&CookieJar::new(), &headers);
        assert!(!status.authenticated);
        assert!(status.user.is_none());
    }

    #[test]
    fn the_session_cookie_is_hardened() {
        let auth = service(AuthProvider::Simple);
        let cookie = auth.session_cookie("abc".into(), true);
        assert_eq!(cookie.name(), SESSION_COOKIE);
        assert_eq!(cookie.value(), "abc");
        assert_eq!(cookie.http_only(), Some(true));
        assert_eq!(cookie.same_site(), Some(SameSite::Lax));
        assert_eq!(cookie.path(), Some("/"));
        assert_eq!(cookie.secure(), Some(true));
    }

    #[test]
    fn the_session_cookie_is_not_secure_over_plain_http() {
        let auth = service(AuthProvider::Simple);
        let cookie = auth.session_cookie("abc".into(), false);
        assert_eq!(cookie.secure(), Some(false));
    }

    #[test]
    fn the_clearing_cookie_matches_the_session_cookie_path() {
        let cookie = AuthService::clearing_cookie();
        assert_eq!(cookie.name(), SESSION_COOKIE);
        assert_eq!(cookie.value(), "");
        assert_eq!(cookie.path(), Some("/"));
    }

    #[test]
    fn forwarded_proto_recognises_https_case_insensitively() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-proto", "HTTPS".parse().expect("value"));
        assert!(request_is_secure(&headers));
    }

    #[test]
    fn forwarded_proto_ignores_plain_http() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-proto", "http".parse().expect("value"));
        assert!(!request_is_secure(&headers));
    }

    #[test]
    fn forwarded_proto_uses_only_the_first_hop() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-proto", "https, http".parse().expect("value"));
        assert!(request_is_secure(&headers));
        headers.insert("x-forwarded-proto", "http, https".parse().expect("value"));
        assert!(!request_is_secure(&headers));
    }

    #[test]
    fn a_short_configured_session_secret_is_rejected_at_construction() {
        let mut config = config_with_password();
        config.session_secret = Some("short".into());
        let error = AuthService::new(&config).expect_err("short secret must be rejected");
        assert!(error.to_string().contains("at least 32 bytes"), "{error}");
    }

    #[test]
    fn a_proxy_service_rejects_an_invalid_identity_header() {
        let mut config = config_with_password();
        config.auth_provider = AuthProvider::Proxy;
        config.auth_proxy_header = "Bad Header".into();
        let error = AuthService::new(&config).expect_err("invalid header must be rejected");
        assert!(
            error.to_string().contains("valid HTTP header name"),
            "{error}"
        );
    }

    #[test]
    fn a_proxy_service_rejects_an_unsafe_logout_url() {
        let mut config = config_with_password();
        config.auth_provider = AuthProvider::Proxy;
        config.auth_proxy_logout_url = Some("javascript:alert(1)".into());
        let error = AuthService::new(&config).expect_err("unsafe url must be rejected");
        assert!(error.to_string().contains("root-relative"), "{error}");
    }

    #[test]
    fn a_proxy_header_with_surrounding_whitespace_still_authenticates() {
        let mut config = config_with_password();
        config.auth_provider = AuthProvider::Proxy;
        config.auth_proxy_header = "  Remote-User  ".into();
        config.auth_proxy_secret = Some("proxy-secret-value".into());
        let auth = AuthService::new(&config).expect("service");

        let mut headers = HeaderMap::new();
        headers.insert("remote-user", "ada".parse().expect("header value"));
        headers.insert(
            PROXY_SECRET_HEADER,
            "proxy-secret-value".parse().expect("header value"),
        );
        assert!(
            auth.is_authenticated(&CookieJar::new(), &headers),
            "a header name validated after trimming must be looked up trimmed"
        );
    }

    #[test]
    fn a_proxy_logout_url_with_surrounding_whitespace_is_trimmed() {
        let mut config = config_with_password();
        config.auth_provider = AuthProvider::Proxy;
        config.auth_proxy_secret = Some("proxy-secret-value".into());
        config.auth_proxy_logout_url = Some("  /logout  ".into());
        let auth = AuthService::new(&config).expect("service");
        let status = auth.status(&CookieJar::new(), &HeaderMap::new());
        assert_eq!(status.logout_url.as_deref(), Some("/logout"));
    }

    #[test]
    fn the_password_hasher_pins_argon2id_parameters() {
        let hash = password_hasher()
            .hash_password(b"hunter2")
            .expect("hash")
            .to_string();
        assert!(
            hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
            "{hash}"
        );
    }

    #[test]
    fn the_login_throttle_allows_the_free_window_and_then_locks() {
        let throttle = LoginThrottle::new();
        for _ in 0..LOGIN_FREE_FAILURES {
            assert_eq!(throttle.reserve("client"), Duration::ZERO);
        }
        assert_eq!(throttle.reserve("client"), LOGIN_BASE_LOCK);
        // While locked, a further attempt reports the remaining lock without
        // extending it.
        let remaining = throttle.reserve("client");
        assert!(
            remaining > Duration::ZERO && remaining <= LOGIN_BASE_LOCK,
            "{remaining:?}"
        );
    }

    #[test]
    fn the_escalation_curve_doubles_and_caps() {
        assert_eq!(escalated_lock(0), Duration::from_secs(30));
        assert_eq!(escalated_lock(1), Duration::from_secs(60));
        assert_eq!(escalated_lock(2), Duration::from_secs(120));
        assert_eq!(escalated_lock(3), Duration::from_secs(240));
        assert_eq!(escalated_lock(8), LOGIN_MAX_LOCK);
        assert_eq!(escalated_lock(100), LOGIN_MAX_LOCK);
    }

    #[test]
    fn a_successful_login_clears_the_throttle() {
        let throttle = LoginThrottle::new();
        for _ in 0..LOGIN_FREE_FAILURES + 1 {
            throttle.reserve("client");
        }
        assert!(throttle.reserve("client") > Duration::ZERO);
        throttle.record_success("client");
        assert_eq!(throttle.reserve("client"), Duration::ZERO);
    }

    #[test]
    fn the_login_throttle_keeps_clients_independent() {
        let throttle = LoginThrottle::new();
        for _ in 0..LOGIN_FREE_FAILURES + 1 {
            throttle.reserve("a");
        }
        assert!(throttle.reserve("a") > Duration::ZERO);
        assert_eq!(throttle.reserve("b"), Duration::ZERO);
    }

    #[test]
    fn the_login_throttle_stays_within_its_entry_cap() {
        let throttle = LoginThrottle::new();
        for index in 0..LOGIN_ENTRY_LIMIT + 10 {
            throttle.reserve(&format!("client-{index}"));
        }
        assert!(throttle.entries().len() <= LOGIN_ENTRY_LIMIT);
    }

    #[test]
    fn the_global_failure_cap_blocks_a_fresh_client() {
        let throttle = LoginThrottle::new();
        for _ in 0..=GLOBAL_FAILURE_LIMIT {
            throttle.record_global_failure();
        }
        assert!(throttle.reserve("fresh-client") > Duration::ZERO);
    }

    #[test]
    fn a_successful_login_clears_the_global_failure_window() {
        let throttle = LoginThrottle::new();
        for _ in 0..=GLOBAL_FAILURE_LIMIT {
            throttle.record_global_failure();
        }
        assert!(throttle.reserve("fresh-client") > Duration::ZERO);
        throttle.record_success("client");
        assert_eq!(throttle.reserve("fresh-client"), Duration::ZERO);
    }

    #[test]
    fn the_login_slot_semaphore_bounds_concurrent_verifications() {
        let auth = service(AuthProvider::Simple);
        let first = auth.try_acquire_login_slot().expect("first slot");
        let second = auth.try_acquire_login_slot().expect("second slot");
        assert!(auth.try_acquire_login_slot().is_none());
        drop(first);
        assert!(auth.try_acquire_login_slot().is_some());
        drop(second);
    }

    #[test]
    fn an_issued_csrf_token_is_url_safe_with_full_entropy() {
        let token = new_csrf_token();
        assert_eq!(token.len(), 43);
        assert!(
            token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "{token}"
        );
        assert_ne!(token, new_csrf_token());
    }

    #[test]
    fn a_csrf_cookie_is_readable_and_lax() {
        let cookie = csrf_cookie("token".into(), true);
        assert_eq!(cookie.name(), CSRF_COOKIE);
        assert_eq!(cookie.http_only(), Some(false));
        assert_eq!(cookie.same_site(), Some(SameSite::Lax));
        assert_eq!(cookie.secure(), Some(true));
        assert_eq!(cookie.path(), Some("/"));
    }

    #[test]
    fn a_matching_csrf_header_and_cookie_are_accepted() {
        let jar = CookieJar::new().add(Cookie::new(CSRF_COOKIE, "token"));
        let mut headers = HeaderMap::new();
        headers.insert(CSRF_HEADER, "token".parse().expect("value"));
        assert!(csrf_matches(&jar, &headers));
    }

    #[test]
    fn a_missing_or_mismatched_csrf_token_is_rejected() {
        let jar = CookieJar::new().add(Cookie::new(CSRF_COOKIE, "token"));
        assert!(!csrf_matches(&jar, &HeaderMap::new()));
        let mut headers = HeaderMap::new();
        headers.insert(CSRF_HEADER, "other".parse().expect("value"));
        assert!(!csrf_matches(&jar, &headers));
        assert!(!csrf_matches(&CookieJar::new(), &headers));
    }

    #[test]
    fn ensure_csrf_cookie_keeps_an_existing_token() {
        let jar = CookieJar::new().add(Cookie::new(CSRF_COOKIE, "token"));
        let jar = ensure_csrf_cookie(jar, false);
        assert_eq!(
            jar.get(CSRF_COOKIE).map(|cookie| cookie.value()),
            Some("token")
        );
    }

    #[test]
    fn ensure_csrf_cookie_issues_one_when_absent_or_empty() {
        let jar = ensure_csrf_cookie(CookieJar::new(), false);
        let issued = jar.get(CSRF_COOKIE).expect("issued cookie");
        assert!(!issued.value().is_empty());
        let empty = CookieJar::new().add(Cookie::new(CSRF_COOKIE, ""));
        let jar = ensure_csrf_cookie(empty, false);
        assert!(!jar.get(CSRF_COOKIE).expect("cookie").value().is_empty());
    }

    #[test]
    fn constant_time_comparison_matches_only_equal_slices() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
        assert!(constant_time_eq(b"", b""));
    }
}
