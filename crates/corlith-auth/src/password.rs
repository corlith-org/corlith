//! Password hashing (argon2id) and the password policy.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use argon2::{
    ARGON2ID_IDENT, Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier,
    Version,
};
use corlith_core::{Error, Result, ValidationErrors, msg};

use crate::fair::{self, FairShare, HashClaim, Ledger};

/// Minimum password length, in characters.
pub const PASSWORD_MIN_LEN: usize = 12;
/// Maximum password length, in characters. Bounds the cost of hashing attacker input.
pub const PASSWORD_MAX_LEN: usize = 1024;

/// Salt for [`PasswordHashing::dummy_verify`]. Its value is irrelevant: the result is
/// discarded; only the time spent matters.
const DUMMY_SALT: &[u8] = b"corlith-dummy-salt";

/// Outcome of checking a password against a stored hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verification {
    /// Wrong password, or the stored hash is unusable.
    Invalid,
    /// Correct password; the hash is at least as strong as the configured parameters.
    Valid,
    /// Correct password, but the hash is weaker than the configured parameters (older
    /// algorithm or version, or a lower memory, time, parallelism or output-length cost)
    /// and should be replaced via [`PasswordHashing::upgrade`]. A hash that is *stronger*
    /// than the configuration is never reported here: rehashing never downgrades.
    ValidNeedsRehash,
}

/// How many Argon2 computations a [`PasswordHashing`] (and its clones) has run.
///
/// Useful for metrics, and for tests that must show which code path ran (for example that
/// a login for an unknown account spent a dummy verification) without timing anything.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HashingStats {
    /// New hashes produced by [`PasswordHashing::hash`] or [`PasswordHashing::upgrade`].
    pub hashes: u64,
    /// Real verifications against a well-formed stored hash.
    pub verifications: u64,
    /// Equal-effort computations whose result is discarded ([`PasswordHashing::dummy_verify`],
    /// or a verification against an unusable stored hash).
    pub dummy_verifications: u64,
    /// The most computations that ever ran at once (never more than
    /// [`PasswordHashing::concurrency`]).
    pub peak_concurrent: u64,
}

#[derive(Debug, Default)]
struct Counters {
    hashes: AtomicU64,
    verifications: AtomicU64,
    dummy_verifications: AtomicU64,
    running: AtomicU64,
    peak_concurrent: AtomicU64,
    #[cfg(any(test, feature = "testing"))]
    probe: ProbeSlot,
}

/// Test support (feature `testing`): awaited as each new hash starts, before it is
/// computed, in the task that asked for the hash. Tests use it to look at the world at that
/// instant (for example, that no lock is held by the hashing task: fifth review V5).
#[cfg(any(test, feature = "testing"))]
pub type HashProbe =
    Arc<dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync>;

/// The probe of a [`PasswordHashing`] and its clones, set at most once.
#[cfg(any(test, feature = "testing"))]
#[derive(Default)]
struct ProbeSlot(std::sync::OnceLock<HashProbe>);

#[cfg(any(test, feature = "testing"))]
impl std::fmt::Debug for ProbeSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.get().is_some() {
            "ProbeSlot(set)"
        } else {
            "ProbeSlot(empty)"
        })
    }
}

/// How many Argon2 computations run at once by default: twice the available parallelism,
/// at least two. Each holds its memory cost (19 MiB by default) while it runs.
fn default_concurrency() -> usize {
    std::thread::available_parallelism()
        .map_or(2, |cores| cores.get().saturating_mul(2))
        .max(2)
}

/// How long a password check waits for a free hashing permit by default before it answers
/// "busy" ([`is_hashing_busy`]; eighth review Y7).
pub const DEFAULT_HASHING_MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The message of the error a password check answers when no hashing permit came free in
/// time ([`PasswordHashing::max_wait`]): try again in a moment.
pub const HASHING_BUSY: &str = "password checks are busy; try again in a moment";

/// Whether `error` is the "busy" answer of a password check that waited
/// [`PasswordHashing::max_wait`] for a hashing permit (nothing was checked).
pub fn is_hashing_busy(error: &Error) -> bool {
    matches!(error, Error::Conflict(message) if message == HASHING_BUSY)
}

/// Argon2id hashing with configurable cost.
///
/// [`Default`] uses the argon2 crate's defaults (Argon2id v19, m=19456 KiB, t=2, p=1, the
/// OWASP baseline). Tests may inject cheaper parameters with [`PasswordHashing::with_cost`].
/// All hashing runs on the blocking thread pool, at most [`concurrency`](Self::concurrency)
/// computations at once (later ones wait their turn), so a flood of logins or redemptions
/// cannot hold more than that many computations' memory (seventh review X3). Clones share
/// their [`HashingStats`] and that bound. Each computation names who it is for (a
/// [`HashClaim`]), and no one client, network or account holds more than its share of the
/// permits ([`FairShare`]; tenth review A1).
#[derive(Debug, Clone)]
pub struct PasswordHashing {
    params: Params,
    counters: Arc<Counters>,
    permits: Arc<tokio::sync::Semaphore>,
    ledger: Arc<Ledger>,
    concurrency: usize,
    max_wait: std::time::Duration,
}

impl Default for PasswordHashing {
    fn default() -> Self {
        Self::new(Params::default())
    }
}

impl PasswordHashing {
    pub fn new(params: Params) -> Self {
        let concurrency = default_concurrency();
        Self {
            params,
            counters: Arc::default(),
            permits: Arc::new(tokio::sync::Semaphore::new(concurrency)),
            ledger: Arc::new(Ledger::new(FairShare::default(), concurrency)),
            concurrency,
            max_wait: DEFAULT_HASHING_MAX_WAIT,
        }
    }

    /// The same hashing, waiting at most `max_wait` (at least a millisecond) for a free permit
    /// before a computation answers "busy" ([`is_hashing_busy`]).
    #[must_use]
    pub fn with_max_wait(mut self, max_wait: std::time::Duration) -> Self {
        self.max_wait = max_wait.max(std::time::Duration::from_millis(1));
        self
    }

    /// How long a computation waits for a free permit at most.
    pub fn max_wait(&self) -> std::time::Duration {
        self.max_wait
    }

    /// The same hashing with at most `concurrency` (at least one) computations at once.
    #[must_use]
    pub fn with_concurrency(mut self, concurrency: usize) -> Self {
        self.concurrency = concurrency.max(1);
        self.permits = Arc::new(tokio::sync::Semaphore::new(self.concurrency));
        self.ledger = Arc::new(Ledger::new(self.ledger.bounds(), self.concurrency));
        self
    }

    /// The same hashing with these per-client, per-network and per-account bounds.
    #[must_use]
    pub fn with_fair_share(mut self, bounds: FairShare) -> Self {
        self.ledger = Arc::new(Ledger::new(bounds, self.concurrency));
        self
    }

    /// The per-client, per-network and per-account bounds.
    pub fn fair_share(&self) -> FairShare {
        self.ledger.bounds()
    }

    /// How many computations run at once at most.
    pub fn concurrency(&self) -> usize {
        self.concurrency
    }

    /// Hashing with explicit costs: memory in KiB, iterations, parallelism.
    pub fn with_cost(m_cost_kib: u32, t_cost: u32, p_cost: u32) -> Result<Self> {
        Params::new(m_cost_kib, t_cost, p_cost, None)
            .map(Self::new)
            .map_err(|error| Error::config(format!("invalid argon2 parameters: {error}")))
    }

    pub fn params(&self) -> &Params {
        &self.params
    }

    /// Argon2 computations run so far by this instance and its clones.
    pub fn stats(&self) -> HashingStats {
        let read = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        HashingStats {
            hashes: read(&self.counters.hashes),
            verifications: read(&self.counters.verifications),
            dummy_verifications: read(&self.counters.dummy_verifications),
            peak_concurrent: read(&self.counters.peak_concurrent),
        }
    }

    /// Test support (feature `testing`): await `probe` as each new hash
    /// ([`hash`](Self::hash), [`upgrade`](Self::upgrade)) starts, in this instance and its
    /// clones. Set once; returns whether this call set it.
    #[cfg(any(test, feature = "testing"))]
    pub fn probe_hashes(&self, probe: HashProbe) -> bool {
        self.counters.probe.0.set(probe).is_ok()
    }

    /// Run CPU-heavy work off the async executor, once a permit is free: at most
    /// [`concurrency`](Self::concurrency) computations run at once, and none waits longer
    /// than [`max_wait`](Self::max_wait) for its turn (eighth review Y7): then it answers
    /// "busy" ([`is_hashing_busy`]) without computing anything, so a flood cannot hold every
    /// legitimate check behind it for an unbounded time. The `claim`'s keys are admitted
    /// first: each holds at most its share and is charged against its rate budget, success
    /// or not (tenth review A1).
    async fn blocking<T: Send + 'static>(
        &self,
        claim: &HashClaim,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T> {
        let deadline = tokio::time::Instant::now() + self.max_wait;
        let permit = fair::admit(&self.ledger, &self.permits, claim, deadline)
            .await
            .map_err(|refused| match refused {
                fair::Refused::Busy => Error::conflict(HASHING_BUSY),
                fair::Refused::Closed(error) => {
                    Error::internal(format!("password hashing is closed: {error}"))
                }
            })?;
        let counters = Arc::clone(&self.counters);
        tokio::task::spawn_blocking(move || {
            let running = counters.running.fetch_add(1, Ordering::SeqCst) + 1;
            counters
                .peak_concurrent
                .fetch_max(running, Ordering::SeqCst);
            let result = work();
            counters.running.fetch_sub(1, Ordering::SeqCst);
            drop(permit);
            result
        })
        .await
        .map_err(|error| Error::internal(format!("blocking task failed: {error}")))
    }

    fn argon2(&self) -> Argon2<'static> {
        argon2_with(self.params.clone())
    }

    /// Hash `password` into a PHC string with a fresh random salt.
    pub async fn hash(&self, password: &str) -> Result<String> {
        self.hash_as(&HashClaim::new(), password).await
    }

    /// [`hash`](Self::hash), for `claim`.
    pub async fn hash_as(&self, claim: &HashClaim, password: &str) -> Result<String> {
        self.hash_with(claim, self.params.clone(), password).await
    }

    /// Rehash a password whose stored hash [needs it](Self::needs_rehash), never lowering
    /// any cost: each of memory, time, parallelism and output length is the larger of the
    /// stored hash's and the configured value, always as Argon2id v19.
    pub async fn upgrade(&self, password: &str, stored_hash: &str) -> Result<String> {
        self.upgrade_as(&HashClaim::new(), password, stored_hash)
            .await
    }

    /// [`upgrade`](Self::upgrade), for `claim`.
    pub async fn upgrade_as(
        &self,
        claim: &HashClaim,
        password: &str,
        stored_hash: &str,
    ) -> Result<String> {
        self.hash_with(claim, self.upgraded_params(stored_hash), password)
            .await
    }

    fn upgraded_params(&self, stored_hash: &str) -> Params {
        let ours = &self.params;
        let theirs = PasswordHash::new(stored_hash)
            .ok()
            .and_then(|parsed| Params::try_from(&parsed).ok());
        let Some(theirs) = theirs else {
            return ours.clone();
        };
        let len = |params: &Params| params.output_len().unwrap_or(Params::DEFAULT_OUTPUT_LEN);
        // Each maximum satisfies the same bounds as the inputs (m >= 8p holds for both, so
        // it holds for the maxima); the fallback is unreachable in practice.
        Params::new(
            ours.m_cost().max(theirs.m_cost()),
            ours.t_cost().max(theirs.t_cost()),
            ours.p_cost().max(theirs.p_cost()),
            Some(len(ours).max(len(&theirs))),
        )
        .unwrap_or_else(|_| ours.clone())
    }

    async fn hash_with(&self, claim: &HashClaim, params: Params, password: &str) -> Result<String> {
        self.counters.hashes.fetch_add(1, Ordering::Relaxed);
        #[cfg(any(test, feature = "testing"))]
        if let Some(probe) = self.counters.probe.0.get() {
            probe().await;
        }
        let argon2 = argon2_with(params);
        let password = password.to_owned();
        self.blocking(claim, move || {
            argon2
                .hash_password(password.as_bytes())
                .map(|hash| hash.to_string())
                .map_err(|error| Error::internal(format!("password hashing failed: {error}")))
        })
        .await?
    }

    /// Check `password` against a stored PHC string.
    pub async fn verify(&self, password: &str, stored_hash: &str) -> Result<Verification> {
        self.verify_as(&HashClaim::new(), password, stored_hash)
            .await
    }

    /// [`verify`](Self::verify), for `claim`.
    pub async fn verify_as(
        &self,
        claim: &HashClaim,
        password: &str,
        stored_hash: &str,
    ) -> Result<Verification> {
        let hashing = self.clone();
        let password = password.to_owned();
        let stored_hash = stored_hash.to_owned();
        let counters = Arc::clone(&self.counters);
        self.blocking(claim, move || {
            let Ok(parsed) = PasswordHash::new(&stored_hash) else {
                // Unusable hashes (including the marker of an account that has no password
                // yet) cost as much as a real check, so they are not told apart by timing.
                counters.dummy_verifications.fetch_add(1, Ordering::Relaxed);
                hashing.spend_dummy_effort(&password);
                return Verification::Invalid;
            };
            counters.verifications.fetch_add(1, Ordering::Relaxed);
            // The hash's own parameters are used for verification, not ours.
            if hashing
                .argon2()
                .verify_password(password.as_bytes(), &parsed)
                .is_err()
            {
                Verification::Invalid
            } else if hashing.is_outdated(&parsed) {
                Verification::ValidNeedsRehash
            } else {
                Verification::Valid
            }
        })
        .await
    }

    /// Spend the same effort as a verification without checking anything. Used when the
    /// account does not exist, so response timing does not reveal whether it does.
    ///
    /// Errs only as [`verify`](Self::verify) would: "busy" ([`is_hashing_busy`]) when no permit
    /// came free in time, so a caller answers an unknown account as it answers a known one.
    pub async fn dummy_verify(&self, password: &str) -> Result<()> {
        self.dummy_verify_as(&HashClaim::new(), password).await
    }

    /// [`dummy_verify`](Self::dummy_verify), for `claim`.
    pub async fn dummy_verify_as(&self, claim: &HashClaim, password: &str) -> Result<()> {
        self.counters
            .dummy_verifications
            .fetch_add(1, Ordering::Relaxed);
        let hashing = self.clone();
        let password = password.to_owned();
        // The outcome is irrelevant; only the time spent matters.
        self.blocking(claim, move || hashing.spend_dummy_effort(&password))
            .await
    }

    fn spend_dummy_effort(&self, password: &str) {
        let _ = self
            .argon2()
            .hash_password_with_salt(password.as_bytes(), DUMMY_SALT);
    }

    /// Whether `stored_hash` is weaker than the configured parameters: not Argon2id v19, or
    /// a lower memory, time, parallelism or output-length cost, or unparseable. A hash
    /// that is stronger in every respect is kept, so a weaker configuration never
    /// downgrades stored passwords.
    pub fn needs_rehash(&self, stored_hash: &str) -> bool {
        PasswordHash::new(stored_hash).map_or(true, |parsed| self.is_outdated(&parsed))
    }

    fn is_outdated(&self, parsed: &PasswordHash) -> bool {
        let current_len = self
            .params
            .output_len()
            .unwrap_or(Params::DEFAULT_OUTPUT_LEN);
        parsed.algorithm != ARGON2ID_IDENT
            || parsed.version != Some(Version::V0x13.into())
            || Params::try_from(parsed).map_or(true, |stored| {
                stored.m_cost() < self.params.m_cost()
                    || stored.t_cost() < self.params.t_cost()
                    || stored.p_cost() < self.params.p_cost()
                    || stored.output_len().unwrap_or(Params::DEFAULT_OUTPUT_LEN) < current_len
            })
    }
}

fn argon2_with(params: Params) -> Argon2<'static> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Check `password` against the policy: length bounds and not equal to the account's
/// username or email. Errors are keyed `password`.
pub fn validate_password(password: &str, username: &str, email: &str) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    check_password(&mut errors, password, username, email);
    errors
}

pub(crate) fn check_password(
    errors: &mut ValidationErrors,
    password: &str,
    username: &str,
    email: &str,
) {
    let length = password.chars().count();
    if length < PASSWORD_MIN_LEN {
        errors.add(
            "password",
            msg!("auth-password-too-short", min = PASSWORD_MIN_LEN),
        );
    }
    if length > PASSWORD_MAX_LEN {
        errors.add(
            "password",
            msg!("auth-password-too-long", max = PASSWORD_MAX_LEN),
        );
    }
    let candidate = password.trim().to_lowercase();
    let same = |identity: &str| {
        let identity = identity.trim();
        !identity.is_empty() && candidate == identity.to_lowercase()
    };
    if same(username) {
        errors.add("password", msg!("auth-password-same-username"));
    }
    if same(email) {
        errors.add("password", msg!("auth-password-same-email"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cheap() -> PasswordHashing {
        PasswordHashing::with_cost(Params::MIN_M_COST, 1, 1).expect("valid params")
    }

    #[test]
    fn policy_enforces_length() {
        assert!(validate_password("correct horse battery", "bob", "bob@example.com").is_empty());
        let short = validate_password("short", "bob", "bob@example.com");
        assert_eq!(short.get("password"), ["must be at least 12 characters"]);
        let exact_min = "a".repeat(PASSWORD_MIN_LEN);
        assert!(validate_password(&exact_min, "bob", "b@x.io").is_empty());
        let exact_max = "é".repeat(PASSWORD_MAX_LEN);
        assert!(validate_password(&exact_max, "bob", "b@x.io").is_empty());
        let long = "a".repeat(PASSWORD_MAX_LEN + 1);
        assert_eq!(
            validate_password(&long, "bob", "b@x.io").get("password"),
            ["must be at most 1024 characters"]
        );
    }

    #[test]
    fn policy_rejects_identity_reuse_case_insensitively() {
        let same_name = validate_password("LongUsername123", "longusername123", "x@example.com");
        assert_eq!(
            same_name.get("password"),
            ["must not be the same as your username"]
        );
        let same_email = validate_password("Someone@Example.com", "someone", "someone@example.com");
        assert_eq!(
            same_email.get("password"),
            ["must not be the same as your email address"]
        );
        // Empty identities are ignored rather than matching an empty-ish password.
        assert!(validate_password("a perfectly fine one", "", "").is_empty());
    }

    #[test]
    fn rejects_invalid_cost() {
        assert!(matches!(
            PasswordHashing::with_cost(1, 1, 1),
            Err(Error::Config(_))
        ));
    }

    #[tokio::test]
    async fn hashes_and_verifies_with_default_parameters() {
        let hashing = PasswordHashing::default();
        assert_eq!(hashing.params().m_cost(), 19_456);
        let hash = hashing.hash("correct horse battery").await.expect("hashes");
        assert!(
            hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
            "{hash}"
        );
        assert_eq!(
            hashing
                .verify("correct horse battery", &hash)
                .await
                .expect("verifies"),
            Verification::Valid
        );
        assert_eq!(
            hashing.verify("wrong", &hash).await.expect("verifies"),
            Verification::Invalid
        );
        assert!(!hashing.needs_rehash(&hash));
    }

    #[tokio::test]
    async fn salts_are_random() {
        let hashing = cheap();
        let a = hashing.hash("same password!").await.expect("hashes");
        let b = hashing.hash("same password!").await.expect("hashes");
        assert_ne!(a, b);
    }

    #[tokio::test]
    async fn detects_outdated_parameters() {
        let old = cheap();
        let new = PasswordHashing::with_cost(Params::MIN_M_COST * 2, 1, 1).expect("valid");
        let hash = old.hash("a long password").await.expect("hashes");
        assert!(!old.needs_rehash(&hash));
        assert!(new.needs_rehash(&hash));
        assert_eq!(
            new.verify("a long password", &hash).await.expect("ok"),
            Verification::ValidNeedsRehash
        );
        // Different iterations, parallelism, output length, algorithm or version.
        for other in [
            PasswordHashing::with_cost(Params::MIN_M_COST, 2, 1).expect("valid"),
            PasswordHashing::with_cost(Params::MIN_M_COST * 2, 1, 2).expect("valid"),
            PasswordHashing::new(Params::new(Params::MIN_M_COST, 1, 1, Some(64)).expect("valid")),
        ] {
            assert!(other.needs_rehash(&hash));
        }
        let argon2i = Argon2::new(Algorithm::Argon2i, Version::V0x13, old.params().clone())
            .hash_password(b"pw")
            .expect("hashes")
            .to_string();
        assert!(old.needs_rehash(&argon2i));
        let v10 = Argon2::new(Algorithm::Argon2id, Version::V0x10, old.params().clone())
            .hash_password(b"pw")
            .expect("hashes")
            .to_string();
        assert!(old.needs_rehash(&v10));
    }

    #[tokio::test]
    async fn never_reports_a_stronger_hash_as_outdated() {
        let weak = cheap();
        let strong = PasswordHashing::with_cost(Params::MIN_M_COST * 4, 3, 2).expect("valid");
        let strong_hash = strong.hash("a long password").await.expect("hashes");
        assert!(!weak.needs_rehash(&strong_hash));
        assert_eq!(
            weak.verify("a long password", &strong_hash)
                .await
                .expect("ok"),
            Verification::Valid
        );
        // Longer output is stronger too.
        let long =
            PasswordHashing::new(Params::new(Params::MIN_M_COST, 1, 1, Some(64)).expect("valid"));
        let long_hash = long.hash("a long password").await.expect("hashes");
        assert!(!weak.needs_rehash(&long_hash));
        // Weaker in a single dimension is enough to need an upgrade.
        let mixed = PasswordHashing::with_cost(Params::MIN_M_COST, 4, 1).expect("valid");
        assert!(mixed.needs_rehash(&strong_hash));
    }

    #[tokio::test]
    async fn upgrades_take_the_stronger_value_of_each_cost() {
        let stored = PasswordHashing::with_cost(Params::MIN_M_COST * 4, 1, 2).expect("valid");
        let stored_hash = stored.hash("a long password").await.expect("hashes");
        let configured = PasswordHashing::with_cost(Params::MIN_M_COST * 2, 3, 1).expect("valid");
        assert!(configured.needs_rehash(&stored_hash));
        let upgraded = configured
            .upgrade("a long password", &stored_hash)
            .await
            .expect("hashes");
        assert!(
            upgraded.starts_with("$argon2id$v=19$m=32,t=3,p=2$"),
            "{upgraded}"
        );
        assert!(!configured.needs_rehash(&upgraded));
        assert!(!stored.needs_rehash(&upgraded));
        assert_eq!(
            configured
                .verify("a long password", &upgraded)
                .await
                .expect("ok"),
            Verification::Valid
        );
        // An older algorithm or an unparseable hash is replaced with the configured costs.
        let argon2i = Argon2::new(Algorithm::Argon2i, Version::V0x13, stored.params().clone())
            .hash_password(b"pw")
            .expect("hashes")
            .to_string();
        let from_i = configured.upgrade("pw", &argon2i).await.expect("hashes");
        assert!(
            from_i.starts_with("$argon2id$v=19$m=32,t=3,p=2$"),
            "{from_i}"
        );
        let from_garbage = configured.upgrade("pw", "garbage").await.expect("hashes");
        assert!(
            from_garbage.starts_with("$argon2id$v=19$m=16,t=3,p=1$"),
            "{from_garbage}"
        );
    }

    #[tokio::test]
    async fn counts_each_kind_of_computation() {
        let hashing = cheap();
        let clone = hashing.clone();
        assert_eq!(hashing.stats(), HashingStats::default());
        let hash = hashing.hash("a long password").await.expect("hashes");
        clone.verify("a long password", &hash).await.expect("ok");
        clone.verify("anything", "not a hash").await.expect("ok");
        hashing
            .dummy_verify("anything")
            .await
            .expect("spends the effort");
        assert_eq!(
            clone.stats(),
            HashingStats {
                hashes: 1,
                verifications: 1,
                dummy_verifications: 2,
                peak_concurrent: 1,
            }
        );
        // Separate instances keep separate counts.
        assert_eq!(cheap().stats(), HashingStats::default());
    }

    /// Seventh review X3: however many computations are asked for at once, no more than the
    /// configured number run at the same time (each holds its memory cost while it runs).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn x3_hashing_concurrency_is_bounded() {
        let hashing = PasswordHashing::with_cost(4096, 2, 1)
            .expect("valid params")
            .with_concurrency(2);
        assert_eq!(hashing.concurrency(), 2);
        let hashes: Vec<_> = (0..16)
            .map(|_| {
                let hashing = hashing.clone();
                tokio::spawn(async move { hashing.hash("a long password").await })
            })
            .collect();
        for hash in hashes {
            hash.await.expect("joins").expect("hashes");
        }
        let stats = hashing.stats();
        assert_eq!(stats.hashes, 16);
        assert!(
            (1..=2).contains(&stats.peak_concurrent),
            "X3: {} computations ran at once",
            stats.peak_concurrent
        );
        assert!(PasswordHashing::default().concurrency() >= 2);
        assert_eq!(cheap().with_concurrency(0).concurrency(), 1);
    }

    #[tokio::test]
    async fn garbage_hashes_never_verify() {
        let hashing = cheap();
        assert!(hashing.needs_rehash("not a hash"));
        assert!(hashing.needs_rehash("$argon2id$v=19$x=1$c2FsdHNhbHQ$aGFzaA"));
        assert_eq!(
            hashing.verify("anything", "not a hash").await.expect("ok"),
            Verification::Invalid
        );
        // Completes without error and without panicking.
        hashing
            .dummy_verify("anything")
            .await
            .expect("spends the effort");
    }
}
