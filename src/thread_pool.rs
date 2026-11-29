// Simple thread pool for implementing parallelism/concurrency.
//
// Essential abstraction here is the JoinSet which lets us spawn groups of similar tasks
// and pipe the finishing ones into the next JoinSet.
//
// This style of threading makes it easy to avoid having multiple threads modify a central data structure. Because
// we have sync points between each JoinSet.
// It also let's us avoid complexity in the threadpool because there is no recursive spawning (tasks that are running in
// the thread pool don't spawn other tasks.).
//
// You can find some clear examples of this style in directory.rs.
//
// We use crossbeam for channels because it is multi-consumer/multi-producer. Which means we can pass the same
// consumer end to every thread in the threadpool, which leads to natural work stealing. crossbeam is also supposedly
// lightweight and high performance so that might be helping the performance maybe?
//
// Keep in mind that the number of threads in this threadpool may be much larger than the number of CPU cores since we want to do
// IO tasks on this threadpool too.

use crossbeam_channel::{Receiver, Sender, unbounded};
use std::thread;

type Job = Box<dyn FnOnce() + Send + 'static>;

pub struct ThreadPool {
    sender: Sender<Job>,
}

impl ThreadPool {
    pub fn new(num_threads: usize) -> Self {
        assert!(num_threads > 0);
        let (tx, rx) = unbounded::<Job>();

        for _ in 0..num_threads {
            let rx = rx.clone();
            thread::spawn(move || {
                while let Ok(job) = rx.recv() {
                    job();
                }
            });
        }

        ThreadPool { sender: tx }
    }

    fn spawn<F, T>(&self, tx: Sender<T>, f: F)
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        let job: Job = Box::new(move || {
            let _ = tx.send(f());
        });

        self.sender.send(job).unwrap();
    }
}

pub struct JoinSet<T> {
    rx: Receiver<T>,
    tx: Sender<T>,
    len: usize,
}

impl<T> JoinSet<T> {
    pub fn new() -> Self {
        let (tx, rx) = unbounded::<T>();
        Self { tx, rx, len: 0 }
    }

    pub fn spawn<F>(&mut self, thread_pool: &ThreadPool, f: F)
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        thread_pool.spawn(self.tx.clone(), f);
        self.len += 1;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn join_next(&mut self) -> Option<T> {
        if self.is_empty() {
            return None;
        }

        let v = self.rx.recv().unwrap();

        assert!(self.len > 0);
        self.len -= 1;

        Some(v)
    }

    pub fn join_all(&mut self) -> Vec<T> {
        let mut out = Vec::with_capacity(self.len());

        while let Some(v) = self.join_next() {
            out.push(v);
        }

        out
    }
}
