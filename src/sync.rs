use dioxus::prelude::Signal;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use crate::{db, types::Speech};

/// Lives at app level so a sync keeps running after the settings modal is closed.
#[derive(Clone, Copy)]
pub struct SyncState {
    pub running: Signal<bool>,
    pub status: Signal<Option<Result<(), String>>>,
}

async fn execute(client: &Client, url: &str, token: &str, stmt: Value) -> Result<Value, String> {
    let body = json!({ "requests": [{ "type": "execute", "stmt": stmt }, { "type": "close" }] });
    let res = client
        .post(format!("{}/v2/pipeline", url))
        .bearer_auth(token)
        .json(&body)
        .send().await.map_err(|e| e.to_string())?;
    let status = res.status();
    let body = res.text().await.map_err(|e| e.to_string())?;
    parse_response(status, &body)
}

/// Errors arrive as a non-2xx status, or as a 200 whose result has `"type": "error"`.
fn parse_response(status: StatusCode, body: &str) -> Result<Value, String> {
    fn message(e: &Value) -> Option<String> {
        e.as_str().or_else(|| e["message"].as_str()).map(str::to_string)
    }
    let parsed = serde_json::from_str::<Value>(body);
    if !status.is_success() {
        let detail = parsed.ok()
            .and_then(|v| message(&v["error"]).or_else(|| message(&v)))
            .unwrap_or_else(|| body.trim().to_string());
        return Err(format!("HTTP {status}: {detail}"));
    }
    let result = &parsed.map_err(|e| e.to_string())?["results"][0];
    if result["type"] != "ok" {
        return Err(message(&result["error"]).unwrap_or_else(|| "Unexpected response from server".into()));
    }
    Ok(result["response"]["result"].clone())
}

async fn exec_sql(client: &Client, url: &str, token: &str, sql: &str, args: Vec<Value>) -> Result<Value, String> {
    let stmt = json!({
        "sql": sql,
        "args": args.iter().map(|v| json!({ "type": "text", "value": v })).collect::<Vec<_>>()
    });
    execute(client, url, token, stmt).await
}

pub async fn push(url: &str, token: &str) -> Result<(), String> {
    let url = url.replace("libsql://", "https://");
    let url = url.as_str();
    let client = Client::new();

    // Ensure schema
    for sql in [
        "CREATE TABLE IF NOT EXISTS debates (id TEXT PRIMARY KEY, motion TEXT NOT NULL, infoslide TEXT NOT NULL DEFAULT '')",
        "CREATE TABLE IF NOT EXISTS speeches (debate_id TEXT NOT NULL, role TEXT NOT NULL, \
         speaker TEXT NOT NULL DEFAULT '', speech TEXT NOT NULL DEFAULT '', \
         rebuttal TEXT NOT NULL DEFAULT '', poi TEXT NOT NULL DEFAULT '', \
         PRIMARY KEY (debate_id, role))",
    ] {
        exec_sql(&client, url, token, sql, vec![]).await?;
    }
    // Migrate remote schema if infoslide column is missing
    exec_sql(&client, url, token,
        "ALTER TABLE debates ADD COLUMN infoslide TEXT NOT NULL DEFAULT ''", vec![]).await.ok();

    for (id, motion) in db::get_debates() {
        let infoslide = db::get_debate(&id).map(|d| d.infoslide.clone()).unwrap_or_default();
        exec_sql(&client, url, token,
            "INSERT OR REPLACE INTO debates (id, motion, infoslide) VALUES (?, ?, ?)",
            vec![json!(id), json!(motion), json!(infoslide)]).await?;

        if let Some(debate) = db::get_debate(&id) {
            for role in ["PM","LO","DPM","DLO","MG","MO","GW","OW"] {
                let s = debate.get_speech(role);
                exec_sql(&client, url, token,
                    "INSERT OR REPLACE INTO speeches (debate_id, role, speaker, speech, rebuttal, poi) \
                     VALUES (?, ?, ?, ?, ?, ?)",
                    vec![json!(id), json!(role), json!(s.speaker), json!(s.speech),
                         json!(s.rebuttal), json!(s.poi)]).await?;
            }
        }
    }
    Ok(())
}

pub async fn pull(url: &str, token: &str) -> Result<(), String> {
    let url = url.replace("libsql://", "https://");
    let url = url.as_str();
    let client = Client::new();

    let debates_res = match exec_sql(&client, url, token, "SELECT id, motion, infoslide FROM debates", vec![]).await {
        // Remote schema from before infoslides existed
        Err(e) if e.contains("no such column") =>
            exec_sql(&client, url, token, "SELECT id, motion, '' FROM debates", vec![]).await?,
        res => res?,
    };
    let rows = debates_res["rows"].as_array().cloned().unwrap_or_default();

    // Fetch everything before touching the local DB, so a failed pull changes nothing
    let mut debates = Vec::new();
    for row in rows {
        let id        = row[0]["value"].as_str().unwrap_or("").to_string();
        let motion    = row[1]["value"].as_str().unwrap_or("").to_string();
        let infoslide = row[2]["value"].as_str().unwrap_or("").to_string();

        let speeches_res = exec_sql(&client, url, token,
            "SELECT role, speaker, speech, rebuttal, poi FROM speeches WHERE debate_id = ?",
            vec![json!(id)]).await?;

        let mut speeches = Vec::new();
        for srow in speeches_res["rows"].as_array().cloned().unwrap_or_default() {
            let role     = srow[0]["value"].as_str().unwrap_or("").to_string();
            let speaker  = srow[1]["value"].as_str().unwrap_or("").to_string();
            let speech   = srow[2]["value"].as_str().unwrap_or("").to_string();
            let rebuttal = srow[3]["value"].as_str().unwrap_or("").to_string();
            let poi      = srow[4]["value"].as_str().unwrap_or("").to_string();
            speeches.push((role, Speech { speaker, speech, rebuttal, poi }));
        }
        debates.push(db::RemoteDebate { id, motion, infoslide, speeches });
    }
    db::import_debates(&debates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_server_errors() {
        let sql = r#"{"results":[{"type":"error","error":{"message":"no such table: debates"}}]}"#;
        assert_eq!(parse_response(StatusCode::OK, sql), Err("no such table: debates".into()));
        let auth = parse_response(StatusCode::UNAUTHORIZED, r#"{"error":"bad token"}"#);
        assert_eq!(auth, Err("HTTP 401 Unauthorized: bad token".into()));
        assert!(parse_response(StatusCode::OK, "{}").is_err());
    }

    #[test]
    fn returns_result_on_success() {
        let ok = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{"rows":[]}}}]}"#;
        assert_eq!(parse_response(StatusCode::OK, ok), Ok(json!({ "rows": [] })));
    }
}
