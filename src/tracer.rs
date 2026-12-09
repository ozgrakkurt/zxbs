// This is the implementation of build profile JSON file generation.
//
// We just generate a JSON file that fits the `chrome://tracing` format which can be opened
// in a chromium based browser and has good enough tooling for our use case.

use std::fmt::Write as _;

use crate::command::CommandKind;
use crate::hash::HashMap;
use crate::interner::{Interner, Str};

#[derive(Clone)]
pub struct Entry {
    pub start: u64,
    pub duration: u64,
    pub entry_name: Str,
    pub part_name: Str,
    pub kind: CommandKind,
    pub entry_index: usize,
    pub slot_index: usize,
}

pub struct Tracer {
    data: Vec<Entry>,
    begin_timestamp: u64,
}

// These are supposed to be defined somewhere in chrome://tracing format documentation/source code somewhere.
//
// Yes, just using 'gray' 'orange' etc. doesn't work.
//
// Taken from:
// https://chromium.googlesource.com/external/trace-viewer/+/bf55211014397cf0ebcd9e7090de1c4f84fc3ac0/tracing/tracing/ui/base/color_scheme.html
const COLORS: [&str; 25] = [
    "thread_state_iowait",
    "thread_state_running",
    "thread_state_runnable",
    "thread_state_sleeping",
    "thread_state_unknown",
    "memory_dump",
    "generic_work",
    "good",
    "bad",
    "terrible",
    "black",
    "rail_response",
    "rail_animate",
    "rail_idle",
    "rail_load",
    "used_memory_column",
    "older_used_memory_column",
    "tracing_memory_column",
    "cq_build_running",
    "cq_build_passed",
    "cq_build_failed",
    "cq_build_abandoned",
    "cq_build_attempt_running",
    "cq_build_attempt_passed",
    "cq_build_attempt_failed",
];

fn command_kind_to_color(kind: CommandKind) -> &'static str {
    let idx = match kind {
        CommandKind::CompileModule => 1,
        CommandKind::CompileToObject => 2,
        CommandKind::ArchiveLib => 3,
        CommandKind::LinkBinary => 4,
        CommandKind::RunBinary => 5,
        CommandKind::RunTest => 6,
        CommandKind::CacheLoad => 7,
        CommandKind::CacheStore => 8,
        CommandKind::TestCmd => 9,
        CommandKind::CompileToAssembly => 10,
        CommandKind::CompileAsmToObject => 11,
        CommandKind::RunFuzz => 12,
    };
    COLORS[idx]
}

impl Tracer {
    pub fn new(begin_timestamp: u64) -> Tracer {
        Tracer {
            data: Vec::new(),
            begin_timestamp,
        }
    }

    pub fn record(&mut self, entry: Entry) {
        self.data.push(entry);
    }

    pub fn print_json(
        &self,
        interner: &Interner,
        top_level_timings: &HashMap<String, (u64, u64)>,
    ) -> String {
        let capacity =
            64 + self.data.len().saturating_mul(128) + top_level_timings.len().saturating_mul(128);
        let mut out = String::with_capacity(capacity);
        out.push_str("{\"traceEvents\":[");

        let mut first = true;
        for (name, timing) in top_level_timings.iter() {
            if !first {
                out.push(',');
            }
            first = false;
            write_trace_event(&mut out, 0, timing.0, timing.1, name, name, COLORS[0]);
        }

        for entry in self.data.iter() {
            if !first {
                out.push(',');
            }
            first = false;

            let name = format!(
                "{}:{}",
                interner.get(entry.entry_name),
                interner.get(entry.part_name)
            );
            let category = format!("{:?}", entry.kind);
            write_trace_event(
                &mut out,
                entry.slot_index + 1,
                entry.start,
                entry.duration,
                &name,
                &category,
                command_kind_to_color(entry.kind),
            );
        }

        out.push_str("],\"beginningOfTime\":");
        write!(&mut out, "{}", self.begin_timestamp).unwrap();
        out.push('}');
        out
    }
}

fn write_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ch if (ch as u32) < 0x20 => {
                write!(out, "\\u{:04x}", ch as u32).unwrap();
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

fn write_trace_event(
    out: &mut String,
    thread_id: usize,
    start: u64,
    duration: u64,
    name: &str,
    category: &str,
    color: &str,
) {
    out.push_str("{\"pid\":0,\"tid\":");
    write!(out, "{}", thread_id).unwrap();
    out.push_str(",\"ts\":");
    write!(out, "{}", start).unwrap();
    out.push_str(",\"ph\":\"X\",\"dur\":");
    write!(out, "{}", duration).unwrap();
    out.push_str(",\"name\":");
    write_json_string(out, name);
    out.push_str(",\"cat\":");
    write_json_string(out, category);
    out.push_str(",\"cname\":");
    write_json_string(out, color);
    out.push('}');
}
