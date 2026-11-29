use std::time::{SystemTime, UNIX_EPOCH};

// Just get unix timestamp as an integer.
pub fn timestamp() -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("Time went backwards");
    u64::try_from(now.as_micros()).unwrap()
}
