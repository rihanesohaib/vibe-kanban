use std::path::{Path, PathBuf};

use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::{assets::asset_dir, log_msg::LogMsg};

pub const EXECUTION_LOGS_DIRNAME: &str = "sessions";

pub fn process_logs_session_dir(session_id: Uuid) -> PathBuf {
    resolve_process_logs_session_dir(&asset_dir(), session_id)
}

pub fn process_log_file_path(session_id: Uuid, process_id: Uuid) -> PathBuf {
    process_log_file_path_in_root(&asset_dir(), session_id, process_id)
}

pub fn process_log_file_path_in_root(root: &Path, session_id: Uuid, process_id: Uuid) -> PathBuf {
    resolve_process_logs_session_dir(root, session_id)
        .join("processes")
        .join(format!("{}.jsonl", process_id))
}

pub struct ExecutionLogWriter {
    path: PathBuf,
    file: tokio::fs::File,
}

impl ExecutionLogWriter {
    pub async fn new(path: PathBuf) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .await?;
        Ok(Self { path, file })
    }

    pub async fn new_for_execution(session_id: Uuid, execution_id: Uuid) -> std::io::Result<Self> {
        Self::new(process_log_file_path(session_id, execution_id)).await
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends and flushes, so the line survives the server exiting right after
    /// (tokio's `File` otherwise finishes writes in the background).
    pub async fn append_jsonl_line(&mut self, jsonl_line: &str) -> std::io::Result<()> {
        self.file.write_all(jsonl_line.as_bytes()).await?;
        self.file.flush().await
    }
}

pub async fn read_execution_log_file(path: &Path) -> std::io::Result<String> {
    tokio::fs::read_to_string(path).await
}

pub fn parse_log_jsonl_lossy(execution_id: Uuid, jsonl: &str) -> Vec<LogMsg> {
    let mut messages = Vec::new();
    let mut bad_lines = 0usize;

    for line in jsonl.lines() {
        if line.trim().is_empty() {
            continue;
        }

        match serde_json::from_str::<LogMsg>(line) {
            Ok(msg) => messages.push(msg),
            Err(e) => {
                bad_lines += 1;
                if bad_lines <= 3 {
                    tracing::warn!(
                        "Skipping unparsable log line for execution {}: {}",
                        execution_id,
                        e
                    );
                }
            }
        }
    }

    if bad_lines > 3 {
        tracing::warn!(
            "Skipped {} unparsable log lines for execution {}",
            bad_lines,
            execution_id
        );
    }

    messages
}

fn uuid_prefix2(id: Uuid) -> String {
    let s = id.to_string();
    s.chars().take(2).collect()
}

fn resolve_process_logs_session_dir(root: &Path, session_id: Uuid) -> PathBuf {
    root.join(EXECUTION_LOGS_DIRNAME)
        .join(uuid_prefix2(session_id))
        .join(session_id.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn appended_line_is_on_disk_before_the_writer_is_dropped() {
        let path = std::env::temp_dir()
            .join(format!("vk-exec-log-{}", Uuid::new_v4()))
            .join("process.jsonl");
        let mut writer = ExecutionLogWriter::new(path.clone()).await.unwrap();

        writer
            .append_jsonl_line("{\"Stdout\":\"partial output\"}\n")
            .await
            .unwrap();

        // Read with blocking std I/O while the writer is still alive, as a
        // process that exits right now would leave the file.
        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert_eq!(on_disk, "{\"Stdout\":\"partial output\"}\n");

        drop(writer);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    fn json_line(msg: &LogMsg) -> String {
        serde_json::to_string(msg).unwrap()
    }

    fn parsed_json(jsonl: &str) -> Vec<String> {
        parse_log_jsonl_lossy(Uuid::nil(), jsonl)
            .iter()
            .map(json_line)
            .collect()
    }

    #[test]
    fn blank_log_input_yields_no_messages() {
        assert!(parsed_json("").is_empty());
        assert!(parsed_json("\n\r\n \t \n").is_empty());
    }

    #[test]
    fn blank_lines_and_a_bad_line_do_not_drop_neighboring_messages() {
        let kept = LogMsg::Stdout("kept".to_string());
        let also = LogMsg::Stderr("also".to_string());
        let jsonl = format!(
            "\n \t \n  {}  \n{{not json\n{}\r\n",
            json_line(&kept),
            json_line(&also),
        );

        assert_eq!(
            parsed_json(&jsonl),
            vec![json_line(&kept), json_line(&also)]
        );
    }

    #[test]
    fn more_than_three_bad_lines_still_return_later_messages() {
        let ready = LogMsg::Ready;
        let stdout = LogMsg::Stdout("line \"two\"".to_string());
        let stderr = LogMsg::Stderr("nope".to_string());
        // Two complete values on one line must be rejected, not silently split.
        let concatenated = format!("{}{}", json_line(&stdout), json_line(&stderr));
        let jsonl = format!(
            "{{\n{{\"Stdout\":\n{concatenated}\nnull\n{}\n{}\n{{\"Stderr\":\"tru",
            json_line(&ready),
            json_line(&stdout),
        );

        assert_eq!(
            parsed_json(&jsonl),
            vec![json_line(&ready), json_line(&stdout)]
        );
    }
}
