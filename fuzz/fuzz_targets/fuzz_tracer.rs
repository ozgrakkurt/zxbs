use honggfuzz::arbitrary::unstructured::Unstructured;
use honggfuzz::fuzz;

use zxbs::command::CommandKind;
use zxbs::hash::HashMap;
use zxbs::interner::Interner;
use zxbs::tracer::{Entry, Tracer};

fn member<'a, 'b>(value: nojson::RawJsonValue<'a, 'b>, name: &str) -> nojson::RawJsonValue<'a, 'b> {
    value.to_member(name).unwrap().required().unwrap()
}

fn u64_member<'a, 'b>(value: nojson::RawJsonValue<'a, 'b>, name: &str) -> u64 {
    u64::try_from(member(value, name)).unwrap()
}

fn str_member<'a, 'b>(value: nojson::RawJsonValue<'a, 'b>, name: &str) -> &'a str {
    member(value, name).as_string_str().unwrap()
}

const KINDS: [CommandKind; 12] = [
    CommandKind::CompileModule,
    CommandKind::CompileToObject,
    CommandKind::CompileAsmToObject,
    CommandKind::CompileToAssembly,
    CommandKind::ArchiveLib,
    CommandKind::LinkBinary,
    CommandKind::RunBinary,
    CommandKind::RunTest,
    CommandKind::RunFuzz,
    CommandKind::CacheLoad,
    CommandKind::CacheStore,
    CommandKind::TestCmd,
];

fn count(fuzz_input: &mut Unstructured, max: usize) -> usize {
    fuzz_input.choose_index(max).unwrap_or(0)
}

fn main() {
    loop {
        fuzz!(|data: &[u8]| {
            let mut fuzz_input = Unstructured::new(data);
            let mut interner = Interner::new();

            let begin = fuzz_input.arbitrary::<u64>().unwrap_or(0);
            let mut tracer = Tracer::new(begin);

            let n_entries = count(&mut fuzz_input, 20);
            for _ in 0..n_entries {
                let entry_idx = count(&mut fuzz_input, 4);
                let part_idx = count(&mut fuzz_input, 4);
                let entry_name = interner.insert(&format!("e{}", entry_idx));
                let part_name = interner.insert(&format!("p{}", part_idx));

                tracer.record(Entry {
                    start: fuzz_input.arbitrary::<u64>().unwrap_or(0),
                    duration: fuzz_input.arbitrary::<u64>().unwrap_or(0),
                    entry_name,
                    part_name,
                    kind: KINDS[count(&mut fuzz_input, KINDS.len())],
                    entry_index: entry_idx,
                    slot_index: count(&mut fuzz_input, 8),
                });
            }

            let mut timings: HashMap<String, (u64, u64)> = HashMap::default();
            let n_timings = count(&mut fuzz_input, 5);
            for idx in 0..n_timings {
                timings.insert(
                    format!("timing{}", idx),
                    (
                        fuzz_input.arbitrary::<u64>().unwrap_or(0),
                        fuzz_input.arbitrary::<u64>().unwrap_or(0),
                    ),
                );
            }

            let json = tracer.print_json(&interner, &timings);
            let parsed = nojson::RawJson::parse(&json).unwrap();
            let root = parsed.value();

            let events: Vec<_> = member(root, "traceEvents").to_array().unwrap().collect();
            assert_eq!(events.len(), n_timings + n_entries);
            assert_eq!(u64_member(root, "beginningOfTime"), begin);

            for event in events {
                assert_eq!(u64_member(event, "pid"), 0);
                assert_eq!(str_member(event, "ph"), "X");
                assert!(member(event, "dur").kind().is_integer());
                assert!(member(event, "ts").kind().is_integer());
                assert!(member(event, "tid").kind().is_integer());
                assert!(member(event, "name").kind().is_string());
                assert!(member(event, "cat").kind().is_string());
                assert!(member(event, "cname").kind().is_string());
            }
        });
    }
}
