//! Opt-in numeric history for saved hosts. No sampler runs independently of
//! the live monitor. Never persist process names, interfaces or mount paths.
use super::monitor::Sample;
use crate::{
    db::{now_ms, Db},
    error::{Error, Result},
    ssh::client::Peer,
};
use rusqlite::params;
use serde::Serialize;

const HOUR: i64 = 3_600_000;
pub const RETENTION: i64 = 168 * HOUR;
const STEP: i64 = 30_000;

#[derive(Serialize)]
pub struct History {
    enabled: bool,
    start: i64,
    end: i64,
    step: i64,
    points: Vec<Point>,
}

#[derive(Serialize)]
pub struct Point {
    at: i64,
    count: i64,
    cpu: f64,
    memory: f64,
    rx: Option<f64>,
    tx: Option<f64>,
    reading: Option<f64>,
    writing: Option<f64>,
    temperature: Option<f64>,
}

/// One representative reading per half-minute, shared across simultaneous
/// viewers. The first reading of each stream has no counter baseline.
#[derive(Default)]
pub struct Recorder {
    started: bool,
    last: Option<i64>,
}
impl Recorder {
    pub fn observe(&mut self, db: &Db, target: &str, peer: &Peer, sample: &Sample) -> Result<()> {
        if !std::mem::replace(&mut self.started, true) || target.starts_with("quick:") {
            return Ok(());
        }
        let now = now_ms();
        let slot = now / STEP;
        if self.last == Some(slot) {
            return Ok(());
        }
        self.last = Some(slot);
        record(db, target, peer, sample, now)
    }
}

fn record(db: &Db, target: &str, peer: &Peer, sample: &Sample, now: i64) -> Result<()> {
    if sample.mem_total == 0 || !sample.cpu.is_finite() {
        return Ok(());
    }
    let memory = 100.0 * sample.mem_used as f64 / sample.mem_total as f64;
    let network = (!sample.interfaces.is_empty()).then(|| {
        sample
            .interfaces
            .values()
            .fold([0.0, 0.0], |mut sum, rate| {
                sum[0] += rate[0];
                sum[1] += rate[1];
                sum
            })
    });
    let conn = db.conn();
    // The SSH login may predate an edit to the saved host. Check its actual
    // address and account in the same statement that tests local consent.
    let written = conn.execute("INSERT OR IGNORE INTO local_metrics
        (target, at, cpu, memory, rx, tx, reading, writing, temperature)
        SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9 FROM local_metric_sources s JOIN hosts h ON h.id=s.target
        WHERE s.target=?1 AND h.deleted_at IS NULL AND h.address=?10 AND h.port=?11 AND h.username=?12",
        params![target,now / STEP * STEP,sample.cpu,memory,network.map(|n|n[0]),network.map(|n|n[1]),
            sample.io.map(|n|n[0]), sample.io.map(|n|n[1]),sample.temperature,peer.address,peer.port,peer.username])?;
    if written > 0 {
        conn.execute("DELETE FROM local_metrics WHERE at < ?1", [now - RETENTION])?;
    }
    Ok(())
}

/// The desktop history view is a local database query, including when offline.
pub fn query(db: &Db, target: &str, hours: u16, action: &str, now: i64) -> Result<History> {
    let step = match hours {
        1 => 60_000,
        24 => 900_000,
        168 => HOUR,
        _ => return Err(Error::Invalid("Invalid history window".into())),
    };
    let start = now - i64::from(hours) * HOUR;
    let mut conn = db.conn();
    let tx = conn.transaction()?;
    if target.starts_with("quick:")
        || !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM hosts WHERE id=?1 AND deleted_at IS NULL)",
            [target],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(Error::NotFound("host"));
    }
    match action {
        "read" => (),
        "enable" => {
            tx.execute(
                "INSERT OR IGNORE INTO local_metric_sources(target) VALUES(?1)",
                [target],
            )?;
        }
        "pause" => {
            tx.execute("DELETE FROM local_metric_sources WHERE target=?1", [target])?;
        }
        "clear" => {
            tx.execute("DELETE FROM local_metrics WHERE target=?1", [target])?;
        }
        _ => return Err(Error::Invalid("Invalid history action".into())),
    }
    let enabled = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM local_metric_sources WHERE target=?1)",
        [target],
        |r| r.get(0),
    )?;
    tx.execute("DELETE FROM local_metrics WHERE at < ?1", [now - RETENTION])?;
    let points = {
        let mut q = tx.prepare("SELECT (at / ?4) * ?4 AS bucket, COUNT(*), AVG(cpu), AVG(memory),
            AVG(rx),AVG(tx),AVG(reading),AVG(writing),AVG(temperature)
            FROM local_metrics WHERE target=?1 AND at >= ?2 AND at <= ?3 GROUP BY bucket ORDER BY bucket")?;
        let rows = q.query_map(params![target, start, now, step], |r| {
            Ok(Point {
                at: r.get(0)?,
                count: r.get(1)?,
                cpu: r.get(2)?,
                memory: r.get(3)?,
                rx: r.get(4)?,
                tx: r.get(5)?,
                reading: r.get(6)?,
                writing: r.get(7)?,
                temperature: r.get(8)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    tx.commit()?;
    Ok(History {
        enabled,
        start,
        end: now,
        step,
        points,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Db, Peer, Sample) {
        let db = Db::in_memory();
        db.conn().execute("INSERT INTO hosts(id,name,address,port,username,auth,created_at,updated_at) VALUES('h','test','host',22,'user','ask',1,1)",[]).unwrap();
        let peer = Peer {
            address: "host".into(),
            port: 22,
            username: "user".into(),
            fingerprint: "fp".into(),
        };
        let sample = Sample {
            cpu: 20.,
            mem_used: 50,
            mem_total: 200,
            ..Default::default()
        };
        (db, peer, sample)
    }
    #[test]
    fn opt_in_sampling_buckets_and_retention() {
        let (db, peer, mut sample) = fixture();
        let now = 400 * HOUR;
        record(&db, "h", &peer, &sample, now - STEP).unwrap();
        assert!(query(&db, "h", 1, "enable", now).unwrap().points.is_empty());
        for ago in [RETENTION + STEP, 2 * HOUR, 2 * STEP, 2 * STEP] {
            record(&db, "h", &peer, &sample, now - ago).unwrap();
        }
        sample.cpu = 60.;
        sample.io = Some([200., 0.]);
        record(&db, "h", &peer, &sample, now - STEP).unwrap();
        let h = query(&db, "h", 1, "pause", now).unwrap();
        assert!(!h.enabled);
        assert_eq!(h.points.len(), 1);
        let p = &h.points[0];
        assert_eq!(
            (p.count, p.cpu, p.memory, p.rx, p.reading),
            (2, 40., 25., None, Some(200.))
        );
        record(&db, "h", &peer, &sample, now).unwrap();
        assert_eq!(query(&db, "h", 24, "read", now).unwrap().points.len(), 2);
        assert_eq!(query(&db, "h", 168, "read", now).unwrap().points.len(), 2);
        assert!(query(&db, "h", 1, "clear", now).unwrap().points.is_empty());
        assert!(query(&db, "h", 168, "read", now).unwrap().points.is_empty());
    }
    #[test]
    fn only_active_endpoint_is_eligible_and_edits_purge_history() {
        let (db, mut peer, sample) = fixture();
        let now = now_ms();
        assert!(query(&db, "quick:abc", 1, "enable", now).is_err());
        assert!(query(&db, "h", 2, "read", now).is_err());
        query(&db, "h", 1, "enable", now).unwrap();
        peer.port = 23;
        record(&db, "h", &peer, &sample, now).unwrap();
        assert!(query(&db, "h", 1, "read", now).unwrap().points.is_empty());
        peer.port = 22;
        let mut recorder = Recorder::default();
        recorder.observe(&db, "h", &peer, &sample).unwrap();
        assert!(query(&db, "h", 1, "read", now).unwrap().points.is_empty());
        recorder.observe(&db, "h", &peer, &sample).unwrap();
        assert_eq!(
            query(&db, "h", 1, "read", now_ms()).unwrap().points.len(),
            1
        );
        db.conn().execute("UPDATE hosts SET port=2222", []).unwrap();
        let cleared = query(&db, "h", 1, "read", now_ms()).unwrap();
        assert!(!cleared.enabled && cleared.points.is_empty());
    }
}
