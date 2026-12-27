use anyhow::Result;
use clap::{Parser, Subcommand};
use haven_core::model::{ConflictStrategy, RestoreRequest};
use haven_ipc::{send_request, IpcRequest};

#[derive(Parser)]
#[command(
    name = "haven",
    version,
    about = "Haven — Fast, reliable, resource-friendly encrypted backup CLI"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Show daemon status, uptime, and memory usage
    Status,
    /// List configured backup jobs
    Jobs,
    /// Trigger an immediate backup for a job ID
    Run { job_id: String },
    /// Preview what a backup would upload or skip without writing anything
    DryRun { job_id: String },
    /// Sync snapshot metadata from remote/local storage into the local cache
    SyncSnapshots { job_id: String },
    /// Pause an active backup
    Pause { job_id: String },
    /// Resume a paused backup
    Resume { job_id: String },
    /// Cancel a running backup
    Cancel { job_id: String },
    /// List snapshots (optionally filtered by job ID)
    Snapshots { job_id: Option<String> },
    /// Restore a snapshot to a target folder or original source location
    Restore {
        job_id: String,
        snapshot_id: String,
        #[arg(default_value = "")]
        destination: String,
        #[arg(long)]
        original: bool,
    },
    /// Verify repository integrity (optionally pass --sample 1..=100 for random sampling)
    Verify {
        job_id: String,
        #[arg(long)]
        sample: Option<u8>,
    },
    /// Prune old snapshots according to GFS retention policy
    Prune { job_id: String },
    /// Send a test notification (desktop | webhook | ntfy | smtp)
    TestNotify { channel: String },
    /// Show aggregated backup statistics
    Stats,
    /// Check GitHub Releases for a newer Haven version
    CheckUpdates,
    /// Gracefully stop the background daemon
    StopDaemon,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let req = match cli.command {
        Commands::Status => IpcRequest::DaemonStatus,
        Commands::Jobs => IpcRequest::ListJobs,
        Commands::Run { job_id } => IpcRequest::RunBackup { job_id },
        Commands::DryRun { job_id } => IpcRequest::DryRunBackup { job_id },
        Commands::SyncSnapshots { job_id } => IpcRequest::SyncRepoSnapshots { job_id },
        Commands::Pause { job_id } => IpcRequest::PauseJob { job_id },
        Commands::Resume { job_id } => IpcRequest::ResumeJob { job_id },
        Commands::Cancel { job_id } => IpcRequest::CancelJob { job_id },
        Commands::Snapshots { job_id } => IpcRequest::ListSnapshots { job_id },
        Commands::Restore {
            job_id,
            snapshot_id,
            destination,
            original,
        } => IpcRequest::Restore(RestoreRequest {
            job_id,
            snapshot_id,
            paths: vec![],
            destination,
            conflict: ConflictStrategy::Rename,
            restore_to_original: original,
        }),
        Commands::Verify { job_id, sample } => IpcRequest::VerifyJob {
            job_id,
            sample_percent: sample,
        },
        Commands::Prune { job_id } => IpcRequest::PruneJob { job_id },
        Commands::TestNotify { channel } => IpcRequest::TestNotification { channel },
        Commands::Stats => IpcRequest::GetStats,
        Commands::CheckUpdates => IpcRequest::CheckUpdates,
        Commands::StopDaemon => IpcRequest::Shutdown,
    };

    let resp = send_request(&req).await?;
    if resp.ok {
        if let Some(data) = resp.data {
            println!("{}", serde_json::to_string_pretty(&data)?);
        } else {
            println!("OK");
        }
    } else {
        eprintln!("Error: {}", resp.error.unwrap_or_else(|| "Unknown error".into()));
        std::process::exit(1);
    }
    Ok(())
}
