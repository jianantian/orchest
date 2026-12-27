//! External read-only consumer of the candidate crates.
use orchest::session::{approval, SqliteSessionStore};
use std::error::Error;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os().nth(1).ok_or("missing SQLite path")?;
    let reader = SqliteSessionStore::open_reader(std::path::PathBuf::from(path)).await?;
    let report = approval::inspect(&reader, "upgrade", approval::system_clock).await?;
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}
