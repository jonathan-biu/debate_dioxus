use crate::types::{Debate, Speech, SPEAKER_ORDER};
use once_cell::sync::OnceCell;
use rusqlite::{params, Connection};
use std::sync::Mutex;

static DB: OnceCell<Mutex<Connection>> = OnceCell::new();

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS debates (
        id        TEXT PRIMARY KEY,
        motion    TEXT NOT NULL,
        infoslide TEXT NOT NULL DEFAULT ''
    );
    CREATE TABLE IF NOT EXISTS speeches (
        debate_id TEXT NOT NULL,
        role      TEXT NOT NULL,
        speaker   TEXT NOT NULL DEFAULT '',
        speech    TEXT NOT NULL DEFAULT '',
        rebuttal  TEXT NOT NULL DEFAULT '',
        poi       TEXT NOT NULL DEFAULT '',
        PRIMARY KEY (debate_id, role),
        FOREIGN KEY (debate_id) REFERENCES debates(id) ON DELETE CASCADE
    );
";

pub fn init() {
    let db_path = dirs::data_local_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("debate_dioxus")
        .join("debate.db3");
    std::fs::create_dir_all(db_path.parent().unwrap()).expect("create data dir");
    let conn = Connection::open(&db_path).expect("open db");
    conn.execute_batch(SCHEMA).expect("init schema");
    // migrate existing DBs that lack the infoslide column
    conn.execute_batch("ALTER TABLE debates ADD COLUMN infoslide TEXT NOT NULL DEFAULT '';")
        .ok();
    DB.set(Mutex::new(conn)).ok();
}

fn with_db<F, T>(f: F) -> T
where
    F: FnOnce(&Connection) -> T,
{
    let guard = DB.get().unwrap().lock().unwrap();
    f(&guard)
}

pub fn get_debates() -> Vec<(String, String)> {
    with_db(|conn| {
        let mut stmt = conn
            .prepare("SELECT id, motion FROM debates ORDER BY rowid")
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect()
    })
}

pub fn create_debate(id: &str, motion: &str, infoslide: &str) {
    with_db(|conn| {
        conn.execute(
            "INSERT INTO debates (id, motion, infoslide) VALUES (?1, ?2, ?3)",
            params![id, motion, infoslide],
        )
        .unwrap();
        for role in ["PM", "LO", "DPM", "DLO", "MG", "MO", "GW", "OW"] {
            conn.execute(
                "INSERT INTO speeches (debate_id, role) VALUES (?1, ?2)",
                params![id, role],
            )
            .unwrap();
        }
    });
}

/// A debate fetched from the remote DB, with the speeches that exist there.
pub struct RemoteDebate {
    pub id: String,
    pub motion: String,
    pub infoslide: String,
    pub speeches: Vec<(String, Speech)>,
}

/// Import remote debates atomically: either all of them are written or none are.
pub fn import_debates(debates: &[RemoteDebate]) -> Result<(), String> {
    with_db(|conn| import_into(conn, debates)).map_err(|e| e.to_string())
}

fn import_into(conn: &Connection, debates: &[RemoteDebate]) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    for d in debates {
        // Not INSERT OR REPLACE: that deletes the old row first, cascading to its speeches
        tx.execute(
            "INSERT INTO debates (id, motion, infoslide) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET motion=excluded.motion, infoslide=excluded.infoslide",
            params![d.id, d.motion, d.infoslide],
        )?;
        for role in SPEAKER_ORDER {
            tx.execute(
                "INSERT OR IGNORE INTO speeches (debate_id, role) VALUES (?1, ?2)",
                params![d.id, role],
            )?;
        }
        for (role, s) in &d.speeches {
            tx.execute(
                "UPDATE speeches SET speaker=?1, speech=?2, rebuttal=?3, poi=?4
                 WHERE debate_id=?5 AND role=?6",
                params![s.speaker, s.speech, s.rebuttal, s.poi, d.id, role],
            )?;
        }
    }
    tx.commit()
}

pub fn delete_debate(id: &str) {
    with_db(|conn| {
        conn.execute("DELETE FROM debates WHERE id=?1", params![id])
            .unwrap();
    });
}

pub fn get_debate(id: &str) -> Option<Debate> {
    with_db(|conn| {
        let (motion, infoslide): (String, String) = conn
            .query_row(
                "SELECT motion, infoslide FROM debates WHERE id=?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok()?;

        let mut stmt = conn
            .prepare("SELECT role, speaker, speech, rebuttal, poi FROM speeches WHERE debate_id=?1")
            .unwrap();

        let mut debate = Debate {
            id: id.to_string(),
            motion,
            infoslide,
            ..Default::default()
        };

        stmt.query_map(params![id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .unwrap()
        .filter_map(|r| r.ok())
        .for_each(|(role, speaker, speech, rebuttal, poi)| {
            let s = Speech {
                speaker,
                speech,
                rebuttal,
                poi,
            };
            match role.as_str() {
                "PM" => debate.pm = s,
                "LO" => debate.lo = s,
                "DPM" => debate.dpm = s,
                "DLO" => debate.dlo = s,
                "MG" => debate.mg = s,
                "MO" => debate.mo = s,
                "GW" => debate.gw = s,
                "OW" => debate.ow = s,
                _ => {}
            }
        });

        Some(debate)
    })
}

pub fn save_speech(debate_id: &str, role: &str, speech: &str, rebuttal: &str, poi: &str) {
    with_db(|conn| {
        conn.execute(
            "UPDATE speeches SET speech=?1, rebuttal=?2, poi=?3
             WHERE debate_id=?4 AND role=?5",
            params![speech, rebuttal, poi, debate_id, role],
        )
        .unwrap();
    });
}

pub fn save_speakers(debate_id: &str, speakers: &[(&str, &str)]) {
    with_db(|conn| {
        for (role, name) in speakers {
            conn.execute(
                "UPDATE speeches SET speaker=?1 WHERE debate_id=?2 AND role=?3",
                params![name, debate_id, role],
            )
            .unwrap();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_updates_without_wiping_speeches() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute_batch(
            "INSERT INTO debates (id, motion) VALUES ('d', 'old');
             INSERT INTO speeches (debate_id, role, speech) VALUES ('d', 'PM', 'local'), ('d', 'LO', 'local');",
        )
        .unwrap();

        let lo = Speech { speech: "remote".into(), ..Default::default() };
        import_into(&conn, &[RemoteDebate {
            id: "d".into(),
            motion: "new".into(),
            infoslide: String::new(),
            speeches: vec![("LO".into(), lo)],
        }])
        .unwrap();

        let speech = |role: &str| -> String {
            conn.query_row("SELECT speech FROM speeches WHERE role=?1", [role], |r| r.get(0)).unwrap()
        };
        let motion: String = conn.query_row("SELECT motion FROM debates", [], |r| r.get(0)).unwrap();
        assert_eq!((motion.as_str(), speech("PM").as_str(), speech("LO").as_str()), ("new", "local", "remote"));
    }
}
