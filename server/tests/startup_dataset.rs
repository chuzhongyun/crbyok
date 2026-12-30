//! Opt-in synthetic 2.0.8 fixture. Never open an existing database.
use crbyok_server::config;
use sqlx::{migrate::Migrator, sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use std::{env, path::PathBuf, str::FromStr};

#[tokio::test]
#[ignore = "invoked only by benchmark-startup.mjs in a fresh directory"]
async fn generate_startup_dataset() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env::var("CRBYOK_DATA_DIR")?);
    assert!(root.is_absolute() && root.file_name().unwrap() == "synthetic");
    assert!(!root.is_symlink() && root.read_dir()?.next().is_none());
    let profile = env::var("BENCH_PROFILE")?;
    let target: i64 = env::var("BENCH_GB")?.parse::<i64>()? * 1_000_000_000;
    let now = chrono::Utc::now().timestamp_millis();
    let open = |url: &str| {
        SqliteConnectOptions::from_str(url)
            .unwrap()
            .create_if_missing(true)
            .auto_vacuum(sqlx::sqlite::SqliteAutoVacuum::Incremental)
    };
    let mut config_db =
        SqliteConnection::connect_with(&open(&config::default_config_database_url()?)).await?;
    sqlx::migrate!("./migrations/config")
        .run(&mut config_db)
        .await?;
    sqlx::query("INSERT INTO providers(id,name,model_type,base_url,secret_ref,has_secret,created_at_ms,updated_at_ms)
        VALUES('synthetic','Benchmark','openai','https://example.invalid','unused',0,1,1)").execute(&mut config_db).await?;
    config_db.close().await?;
    let mut db =
        SqliteConnection::connect_with(&open(&config::default_runtime_database_url()?)).await?;
    let initial = Migrator {
        migrations: std::borrow::Cow::Owned(
            sqlx::migrate!("./migrations/runtime")
                .iter()
                .take(3)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    initial.run(&mut db).await?;
    sqlx::query("PRAGMA application_id=1128418130")
        .execute(&mut db)
        .await?;
    let insert = "INSERT INTO llm_calls(call_id,run_id,conversation_id,provider_call_index,model_hash,provider_type,provider_url,request_type,request_url,model_id,display_name,status,created_at_ms,message_count,tool_count,detailed,input_tokens,cache_read_tokens,cache_write_tokens,output_tokens)";
    sqlx::query(&format!("{insert} VALUES('ok','r','c',0,'bench','openai-chat','','openai-chat','','m','M','completed',?1,1,0,1,12,2,1,4),
    ('err','r','c',1,'bench','anthropic','','anthropic','','m','M','error',?1,1,0,0,5,1,0,2)")).bind(now-60000).execute(&mut db).await?;
    let mut i = 0;
    loop {
        let bytes:i64=sqlx::query_scalar("SELECT (page_count-freelist_count)*page_size FROM pragma_page_count,pragma_freelist_count,pragma_page_size").fetch_one(&mut db).await?;
        if bytes >= target {
            break;
        }
        let mut tx = db.begin().await?;
        let old = now - 45 * 86400000_i64;
        match profile.as_str() {
            "calls" | "dense" => {
                let anchor = if profile == "dense" {
                    now - 120000
                } else {
                    old
                };
                sqlx::query(&format!("WITH RECURSIVE n(x) AS (SELECT ?1 UNION ALL SELECT x+1 FROM n WHERE x<?1+9999)
                {insert} SELECT 'c'||x,'r'||x,'cv'||x,0,'m'||(x%8),'openai-chat','https://example.invalid','openai-chat','','m','M','completed',?2-(x*101)%2000000000,1,0,0,1,0,0,1 FROM n"))
                .bind(i*10000).bind(anchor).execute(&mut *tx).await?;
            }
            "chunks" => {
                sqlx::query("INSERT INTO llm_call_response_chunks(call_id,seq,received_offset_ms,data,byte_count) VALUES ('ok',?1,?1,randomblob(1048576),1048576)").bind(i).execute(&mut *tx).await?;
            }
            "conversations" | "mixed" => {
                sqlx::query("INSERT INTO conversations(conversation_id,updated_at_ms,message_count,payload_bytes) VALUES(?1,?2,1,65536)").bind(i).bind(old).execute(&mut *tx).await?;
                sqlx::query("INSERT INTO messages(conversation_id,message_id,role,origin,payload_json,created_at_ms) VALUES(?1,'m','user','user',json_object('text',hex(randomblob(32768))),?2)").bind(i).bind(old).execute(&mut *tx).await?;
                sqlx::query("INSERT INTO conversation_checkpoints(conversation_id,state_digest,created_at_ms) VALUES(?1,randomblob(32),?2)").bind(i).bind(old).execute(&mut *tx).await?;
                sqlx::query("INSERT INTO checkpoint_messages(checkpoint_id,ordinal,conversation_id,message_id) VALUES(last_insert_rowid(),0,?1,'m')").bind(i).execute(&mut *tx).await?;
                if profile == "mixed" {
                    use sha2::{Digest, Sha256};
                    let data = vec![i as u8; 4096];
                    let hash = Sha256::digest(&data);
                    let hex = format!("{hash:x}");
                    let dir = config::runtime_db_path()?
                        .parent()
                        .unwrap()
                        .join("objects/sha256")
                        .join(&hex[..2])
                        .join(&hex[2..4]);
                    std::fs::create_dir_all(&dir)?;
                    std::fs::write(dir.join(format!("{hex}.blob")), data)?;
                    sqlx::query("INSERT OR IGNORE INTO cas_objects(digest,kind,byte_count,created_at_ms) VALUES(?1,'trace',4096,?2)").bind(hash.to_vec()).bind(old).execute(&mut *tx).await?;
                    sqlx::query("INSERT INTO cursor_run_traces(request_id,route,status,received_at_ms) VALUES(?1,'cursor_official','completed',?2)").bind(i).bind(old).execute(&mut *tx).await?;
                    sqlx::query("INSERT INTO cursor_run_trace_artifacts(request_id,seq,artifact_type,source,digest,created_at_ms) VALUES(?1,0,'response','cursor_official',?2,?3)").bind(i).bind(hash.to_vec()).bind(old).execute(&mut *tx).await?;
                }
            }
            _ => panic!("unknown dataset"),
        }
        tx.commit().await?;
        i += 1;
    }
    db.close().await?;
    Ok(())
}
