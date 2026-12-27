//! Fila de tarefas em segundo plano, com o que está na tela passando à frente.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Uma tarefa por jogo, identificada pela chave dele.
pub struct Queue<T> {
    jobs: Mutex<VecDeque<(String, T)>>,
    /// Durante o jogo, a CPU é toda dele.
    paused: AtomicBool,
    closed: AtomicBool,
    wake: Condvar,
}

impl<T> Queue<T> {
    pub fn new(jobs: impl Iterator<Item = (String, T)>) -> Self {
        Self {
            jobs: Mutex::new(jobs.collect()),
            paused: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            wake: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<(String, T)>> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Próxima tarefa, esperando se a fila estiver em pausa. `None` no fim.
    pub fn next(&self) -> Option<(String, T)> {
        let mut jobs = self.lock();
        loop {
            if self.is_closed() {
                return None;
            }
            if !self.paused.load(Ordering::Relaxed) {
                return jobs.pop_front();
            }
            jobs = self.wake.wait(jobs).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Passa um jogo para a frente.
    pub fn hurry(&self, key: &str) {
        let mut jobs = self.lock();
        if let Some(position) = jobs.iter().position(|job| job.0 == key)
            && position > 0
            && let Some(job) = jobs.remove(position)
        {
            jobs.push_front(job);
        }
    }

    pub fn remaining(&self) -> usize {
        self.lock().len()
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    pub fn pause(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
        self.wake.notify_all();
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.wake.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// Dorme, mas acorda na hora se a fila for fechada. Devolve se segue aberta.
    pub fn sleep(&self, time: Duration) -> bool {
        let jobs = self.lock();
        let closed = |_: &mut VecDeque<(String, T)>| !self.is_closed();
        drop(self.wake.wait_timeout_while(jobs, time, closed));
        !self.is_closed()
    }
}
