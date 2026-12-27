pub fn poll_worker<T: Clone>(value: &T) -> T {
    value.clone()
}

pub fn start_worker(value: &str) -> &str {
    poll_worker(&value)
}
