//! JSONL reader and writer for Schema-1 AI timing traces (`aa_play::ai::timing`).
//!
//! Timing traces capture strictly timing and queue-shape metadata (no command
//! payloads, no target identifiers, no RNG states).
use aa_play::ai::timing::{MeasuredTiming, TimingEvent, TimingTrace, parse_jsonl};
use anyhow::{Context, Result};
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::Path;

pub(super) fn write_jsonl(path: &Path, trace: &TimingTrace) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating timing trace directory {}", parent.display()))?;
    }
    let file = File::create(path)
        .with_context(|| format!("creating timing trace {}", path.display()))?;
    let mut writer = BufWriter::new(file);
    trace
        .write_jsonl(&mut writer)
        .with_context(|| format!("writing timing trace {}", path.display()))
}

#[allow(dead_code)]
pub(super) fn load_events(path: &Path) -> Result<Vec<TimingEvent>> {
    let file = File::open(path)
        .with_context(|| format!("opening timing trace {}", path.display()))?;
    parse_jsonl(BufReader::new(file))
        .with_context(|| format!("parsing timing trace {}", path.display()))
}

pub(super) fn load_measured(path: &Path) -> Result<MeasuredTiming> {
    let events = load_events(path)?;
    MeasuredTiming::from_events(&events)
        .with_context(|| format!("validating measured timing trace {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_play::ai::timing::{BatchSource, Phase, TimingEventKind};

    fn temp_path(label: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("aa-timing-trace-{label}-{}-{nanos}.jsonl", std::process::id()))
    }

    #[test]
    fn write_parse_and_load_measured_round_trip() {
        let mut trace = TimingTrace::new();
        trace.record(0, 0, 0.0, 0.0, TimingEventKind::Startup { ai_players: 2, order_speed: 1.0 });
        trace.record(
            62,
            1,
            0.0625,
            0.0,
            TimingEventKind::BatchCreated {
                kingdom: 0,
                source: BatchSource::Strategic,
                requested: 2,
                accepted: 2,
                base_ms: 62,
                reaction_ms: 0,
                spacing_ms: 50.0,
                release_ms: 0,
                due_ms: vec![62, 112],
            },
        );
        trace.record(
            62,
            1,
            0.0625,
            0.0,
            TimingEventKind::QueuePoll {
                poll_ms: 62,
                head_due_ms: Some(62),
                popped: 1,
                remaining: 1,
            },
        );
        trace.record(
            124,
            1,
            0.0625,
            0.0,
            TimingEventKind::QueuePoll {
                poll_ms: 124,
                head_due_ms: Some(112),
                popped: 1,
                remaining: 0,
            },
        );
        trace.record(
            124,
            1,
            0.0625,
            0.0,
            TimingEventKind::ReactiveYieldResume {
                kingdom: 0,
                phase: Phase::End,
                think_count: 1,
                next_due: 2.0625,
            },
        );
        trace.record(
            124,
            1,
            0.0625,
            0.0,
            TimingEventKind::OrderCutoff {
                record: 1,
                deliver: true,
                accepted_orders: 2,
                deferred_orders: 0,
                order_speed: 1.0,
            },
        );
        let path = temp_path("round-trip");
        write_jsonl(&path, &trace).unwrap();
        let events = load_events(&path).unwrap();
        assert_eq!(events, trace.events);
        let measured = load_measured(&path).unwrap();
        assert_eq!(measured.polls_for(1), Some(&[62u64, 124u64][..]));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rejects_forbidden_fields_wrong_schema_and_non_monotonic_seq() {
        for forbidden in ["command", "payload", "rng", "state"] {
            let path = temp_path(forbidden);
            let content = format!(
                r#"{{"schema":1,"seq":0,"elapsed_ms":0,"world_tick":0,"world_time":0.0,"begin_time":0.0,"event":"startup","ai_players":1,"order_speed":1.0,"{forbidden}":123}}"#
            );
            std::fs::write(&path, content).unwrap();
            assert!(load_measured(&path).is_err(), "should reject `{forbidden}`");
            let _ = std::fs::remove_file(&path);
        }

        let schema_path = temp_path("bad-schema");
        std::fs::write(
            &schema_path,
            r#"{"schema":99,"seq":0,"elapsed_ms":0,"world_tick":0,"world_time":0.0,"begin_time":0.0,"event":"startup","ai_players":1,"order_speed":1.0}"#,
        )
        .unwrap();
        assert!(load_measured(&schema_path).is_err());
        let _ = std::fs::remove_file(&schema_path);

        let seq_path = temp_path("bad-seq");
        std::fs::write(
            &seq_path,
            concat!(
                r#"{"schema":1,"seq":2,"elapsed_ms":0,"world_tick":0,"world_time":0.0,"begin_time":0.0,"event":"startup","ai_players":1,"order_speed":1.0}"#,
                "\n",
                r#"{"schema":1,"seq":1,"elapsed_ms":62,"world_tick":1,"world_time":0.0625,"begin_time":0.0,"event":"queue_poll","poll_ms":62,"head_due_ms":null,"popped":0,"remaining":0}"#,
            ),
        )
        .unwrap();
        assert!(load_measured(&seq_path).is_err());
        let _ = std::fs::remove_file(&seq_path);
    }
}
