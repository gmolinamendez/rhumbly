use std::fmt::Debug;

mod diagnostic;

pub trait Worker {
    fn run(&self) -> i32;
}

pub struct LocalWorker;
impl Worker for LocalWorker {
    fn run(&self) -> i32 {
        7
    }
}

pub fn parity_leaf() -> i32 {
    1
}

pub fn parity_entry(worker: &dyn Worker) -> i32 {
    let direct = parity_leaf();
    direct + worker.run()
}

fn parity_uncalled() -> i32 {
    0
}
