//! Device-local limits. Admission and policy changes take the same queue lock.
use super::{Progress, Transfers};
use crate::{
    db::{meta_get, meta_set, Db},
    error::{Error, Result},
};
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::Semaphore,
    time::{sleep, sleep_until, Instant},
};

const KEY: &str = "local.transfer.policy";
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    pub parallel: usize,
    pub kib: u32,
    pub retries: u8,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            parallel: 3,
            kib: 0,
            retries: 1,
        }
    }
}
impl Policy {
    fn valid(&self) -> bool {
        (1..=8).contains(&self.parallel)
            && (self.kib == 0 || (64..=1_048_576).contains(&self.kib))
            && self.retries <= 3
    }
}
impl Transfers {
    pub fn load(db: &Db) -> Result<Self> {
        let policy = meta_get(&db.conn(), KEY)?
            .and_then(|bytes| serde_json::from_slice::<Policy>(&bytes).ok())
            .filter(Policy::valid)
            .unwrap_or_default();
        Ok(Self::with_policy(policy))
    }
    pub(super) fn with_policy(policy: Policy) -> Self {
        Self {
            gate: Mutex::new((policy, Arc::new(Semaphore::new(policy.parallel)))),
            running: Mutex::default(),
        }
    }
    pub fn policy(&self) -> Policy {
        self.gate.lock().unwrap_or_else(|e| e.into_inner()).0
    }
    pub fn configure(&self, db: &Db, policy: Policy) -> Result<()> {
        if !policy.valid() {
            return Err(Error::Invalid("Invalid transfer limits".into()));
        }
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if !running.is_empty() {
            return Err(Error::Invalid("Transfer queue is busy".into()));
        }
        let mut gate = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        meta_set(&db.conn(), KEY, &serde_json::to_vec(&policy)?)?;
        *gate = (policy, Arc::new(Semaphore::new(policy.parallel)));
        Ok(())
    }
}
impl Progress {
    // Pace payload (including remote verification reads) by bytes, not file size.
    // Keep one deadline per job across files, without banking unused idle time.
    pub(super) async fn pace(&self, bytes: usize) -> Result<()> {
        if self.policy.kib == 0 {
            return self.ready().await;
        }
        let now = Instant::now();
        let duration = Duration::from_secs_f64(bytes as f64 / (self.policy.kib as f64 * 1024.0));
        let until = {
            let mut deadline = self.deadline.lock().unwrap_or_else(|e| e.into_inner());
            *deadline = (*deadline + duration).max(now);
            *deadline
        };
        if until > now {
            tokio::select! {
                () = sleep_until(until) => (),
                () = self.cancel.cancelled() => return Err(Error::Cancelled),
            }
        }
        self.ready().await
    }
    /// Waits before another attempt, or returns the error if it is final. The
    /// caller counts the resume, since several files can share one.
    pub(super) async fn retry(&self, attempt: u8, error: Error) -> Result<()> {
        if attempt >= self.policy.retries
            || !matches!(error, Error::SftpClosed | Error::SftpTimeout)
        {
            return Err(error);
        }
        tokio::select! {
            () = sleep(Duration::from_millis(400 << attempt)) => self.ready().await,
            () = self.cancel.cancelled() => Err(Error::Cancelled),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Direction, State};
    use super::*;
    #[tokio::test]
    async fn policy_persists_and_waiting_cancellation_does_not_take_a_slot() {
        let db = Db::in_memory();
        let queue = Arc::new(Transfers::default());
        let policy = Policy {
            parallel: 1,
            kib: 64,
            retries: 0,
        };
        for invalid in [
            Policy {
                parallel: 0,
                ..policy
            },
            Policy { kib: 1, ..policy },
            Policy {
                retries: 4,
                ..policy
            },
        ] {
            assert!(queue.configure(&db, invalid).is_err());
        }
        queue.configure(&db, policy).unwrap();
        assert_eq!(Transfers::load(&db).unwrap().policy(), policy);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let submit = || {
            let tx = tx.clone();
            queue.enqueue(
                None,
                "file".into(),
                Direction::Upload,
                Arc::new(move |u| {
                    let _ = tx.send((u.id, u.state));
                }),
                |p| async move {
                    p.cancel.cancelled().await;
                    Err(Error::Cancelled)
                },
            )
        };
        let first = submit();
        while rx.recv().await.unwrap().1 != State::Running {}
        let second = submit();
        assert!(queue.configure(&db, Policy::default()).is_err());
        queue.cancel(&second);
        tokio::time::timeout(Duration::from_secs(1), async {
            while let Some((id, state)) = rx.recv().await {
                if id == second && state != State::Queued {
                    assert_eq!(state, State::Cancelled);
                    break;
                }
            }
        })
        .await
        .unwrap();
        queue.cancel(&first);
    }
    #[tokio::test]
    async fn pacing_and_backoff_are_cancellable_and_conflicts_never_retry() {
        let mut p = Progress::new(Default::default());
        p.policy.kib = 64;
        assert!(
            tokio::time::timeout(Duration::from_millis(20), p.pace(65536))
                .await
                .is_err()
        );
        assert_eq!(p.retry(0, Error::Conflict).await, Err(Error::Conflict));
        assert_eq!(p.retry(1, Error::SftpClosed).await, Err(Error::SftpClosed));
        p.cancel.cancel();
        assert_eq!(p.retry(0, Error::SftpTimeout).await, Err(Error::Cancelled));
        assert_eq!(p.pace(65536).await, Err(Error::Cancelled));
    }
}
