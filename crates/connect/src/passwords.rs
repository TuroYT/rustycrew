//! Hashing passwords with Argon2id, a few at a time: each takes 19 MiB and a processor.

use anyhow::Context;
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const AT_ONCE: usize = 2;
/// How many more may wait for their turn.
const WAITING: usize = 8;
/// Passwords of strangers who sign up, hashing and waiting. One hashes at a time, so that they
/// never take every place from those who sign in.
const STRANGERS: usize = 4;
/// Passwords typed in browsers that never signed in here, checked and waiting. The other places
/// stay free for those that did.
const NEWCOMERS: usize = 6;

pub struct Passwords {
    admitted: Arc<Semaphore>,
    running: Arc<Semaphore>,
    strangers: Arc<Semaphore>,
    stranger_running: Arc<Semaphore>,
    newcomers: Arc<Semaphore>,
    /// The hash of a password that nobody knows.
    decoy: String,
}

/// Too many passwords are being checked.
#[derive(Debug)]
pub struct Busy;

impl Passwords {
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self {
            admitted: Arc::new(Semaphore::new(AT_ONCE + WAITING)),
            running: Arc::new(Semaphore::new(AT_ONCE)),
            strangers: Arc::new(Semaphore::new(STRANGERS)),
            stranger_running: Arc::new(Semaphore::new(1)),
            newcomers: Arc::new(Semaphore::new(NEWCOMERS)),
            decoy: hash(&crate::util::random_token())?,
        })
    }

    pub async fn hash(&self, password: String) -> Result<anyhow::Result<String>, Busy> {
        self.run(move || hash(&password)).await
    }

    /// As [`Self::hash`], for someone who has no account yet.
    pub async fn hash_of_stranger(&self, password: String) -> Result<anyhow::Result<String>, Busy> {
        let admitted = self.strangers.clone().try_acquire_owned();
        let admitted = admitted.map_err(|_| Busy)?;
        let running = self.stranger_running.clone().acquire_owned().await;
        let places = (admitted, running.map_err(|_| Busy)?);
        self.run(move || {
            let _places = places;
            hash(&password)
        })
        .await
    }

    /// Without a hash, takes as long as with one: the time does not tell whether a name exists.
    pub async fn verify(&self, password: String, known: Option<String>) -> Result<bool, Busy> {
        self.compare(password, known, None).await
    }

    /// As [`Self::verify`], for a browser that never signed in here.
    pub async fn verify_of_newcomer(
        &self,
        password: String,
        known: Option<String>,
    ) -> Result<bool, Busy> {
        let place = self.newcomers.clone().try_acquire_owned();
        let place = place.map_err(|_| Busy)?;
        self.compare(password, known, Some(place)).await
    }

    async fn compare(
        &self,
        password: String,
        known: Option<String>,
        place: Option<OwnedSemaphorePermit>,
    ) -> Result<bool, Busy> {
        let exists = known.is_some();
        let known = known.unwrap_or_else(|| self.decoy.clone());
        let check = move || {
            let _place = place;
            Argon2::default()
                .verify_password(password.as_bytes(), known.as_str())
                .is_ok()
        };
        Ok(self.run(check).await? && exists)
    }

    /// The place is kept until the work ends, also when the visitor has gone.
    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Busy> {
        let admitted = self.admitted.clone().try_acquire_owned();
        let admitted: OwnedSemaphorePermit = admitted.map_err(|_| Busy)?;
        let running = self.running.clone().acquire_owned().await;
        let running = running.map_err(|_| Busy)?;
        let work = tokio::task::spawn_blocking(move || {
            let _places = (admitted, running);
            work()
        });
        work.await.map_err(|_| Busy)
    }
}

fn hash(password: &str) -> anyhow::Result<String> {
    let hash = Argon2::default().hash_password(password.as_bytes());
    Ok(hash.context("cannot hash the password")?.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_the_right_password_passes() {
        let passwords = Passwords::new().unwrap();
        let hash = passwords.hash("é long enough".into()).await.unwrap();
        let hash = hash.unwrap();
        assert!(
            hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
            "{hash}"
        );
        let check = async |typed: &str, hash: Option<&str>| {
            let hash = hash.map(str::to_owned);
            passwords.verify(typed.into(), hash).await.unwrap()
        };
        assert!(check("é long enough", Some(&hash)).await);
        assert!(!check("e long enough", Some(&hash)).await);
        assert!(!check("", Some(&hash)).await);
        assert!(!check("é long enough", None).await);
        assert!(!check("é long enough", Some("damaged")).await);
    }

    #[tokio::test]
    async fn strangers_cannot_keep_out_those_who_sign_in() {
        let passwords = Arc::new(Passwords::new().unwrap());
        let strangers: Vec<_> = (0..40)
            .map(|_| {
                let passwords = passwords.clone();
                tokio::spawn(async move {
                    let hash = passwords.hash_of_stranger("a long password".into()).await;
                    hash.is_ok()
                })
            })
            .collect();
        tokio::task::yield_now().await;
        assert!(passwords.verify("anyone".into(), None).await.is_ok());
        let mut through = 0;
        for stranger in strangers {
            through += usize::from(stranger.await.unwrap());
        }
        assert_eq!(through, STRANGERS);
    }

    #[tokio::test]
    async fn newcomers_leave_places_for_those_who_were_here_before() {
        let passwords = Passwords::new().unwrap();
        // As many newcomers as may come, none of them done.
        let many = u32::try_from(NEWCOMERS).unwrap();
        let theirs = passwords.newcomers.clone().acquire_many_owned(many).await;
        let places = passwords.admitted.clone().acquire_many_owned(many).await;
        let one_more = passwords.verify_of_newcomer("anything".into(), None).await;
        assert!(one_more.is_err());
        assert!(!passwords.verify("anything".into(), None).await.unwrap());
        drop((theirs, places));
        for _ in 0..=NEWCOMERS {
            let later = passwords.verify_of_newcomer("anything".into(), None).await;
            assert!(!later.unwrap());
        }
    }

    #[tokio::test]
    async fn a_crowd_is_turned_away() {
        let passwords = Passwords::new().unwrap();
        let (open, gate) = std::sync::mpsc::channel::<()>();
        let gate = Arc::new(std::sync::Mutex::new(gate));
        let mut waiting = Vec::new();
        for _ in 0..AT_ONCE + WAITING {
            let gate = gate.clone();
            let mut work = Box::pin(passwords.run(move || gate.lock().unwrap().recv().unwrap()));
            assert!(futures_poll(&mut work).await.is_none());
            waiting.push(work);
        }
        assert!(passwords.run(|| ()).await.is_err());
        for _ in 0..waiting.len() {
            open.send(()).unwrap();
        }
        for work in waiting {
            work.await.unwrap();
        }
        assert!(passwords.run(|| ()).await.is_ok());
    }

    /// Polls once.
    async fn futures_poll<F: Future + Unpin>(future: &mut F) -> Option<F::Output> {
        std::future::poll_fn(|cx| {
            std::task::Poll::Ready(match std::pin::Pin::new(&mut *future).poll(cx) {
                std::task::Poll::Ready(value) => Some(value),
                std::task::Poll::Pending => None,
            })
        })
        .await
    }
}
