//! External read-only consumer of the candidate crates.
use orchest::{
    session::{
        approval,
        results::{read_results, ResultQuery},
        SqliteSessionStore,
    },
    trajectory::{ArchiveStatus, Disclosure, Trajectory},
};
use std::{error::Error, path::PathBuf};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let directory = PathBuf::from(args.next().ok_or("missing case directory")?);
    let reader = SqliteSessionStore::open_reader(directory.join("db")).await?;
    let report = approval::inspect(&reader, "upgrade", approval::system_clock).await?;
    let approval = report.approvals.first().ok_or("missing approval")?;
    let query = ResultQuery::new(approval.key.address.clone());
    let page = read_results(&reader, &query).await?;
    assert_eq!(Some(page.through), report.durable_seq);
    let allow = Disclosure::default();

    // The second process must reproduce the original prefix after recovery.
    let id = if let Some(previous) = args.next() {
        let through = previous
            .to_str()
            .ok_or("invalid position")?
            .parse::<u64>()?;
        assert!(through < page.through);
        let old = Trajectory::committed("before", &reader, &page.address, through, &allow).await?;
        assert_eq!(old.archive(&directory).await?, ArchiveStatus::Unchanged);
        let mut delta = query;
        delta.after = through;
        let new = read_results(&reader, &delta).await?;
        assert_eq!(new.results.len(), 1);
        assert_eq!(new.results.last(), page.results.last());

        "after"
    } else {
        "before"
    };
    let doc = Trajectory::committed(id, &reader, &page.address, page.through, &allow).await?;
    assert_eq!(doc.archive(&directory).await?, ArchiveStatus::Created);
    assert_eq!(doc.archive(&directory).await?, ArchiveStatus::Unchanged);

    let mut page = serde_json::to_value(page)?;
    page["kind"] = "page".into();
    println!("{}", serde_json::json!({"report": report, "page": page}));
    Ok(())
}
