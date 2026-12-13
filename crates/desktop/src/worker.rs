use crate::{DesktopAction, DesktopBackend, DesktopSnapshot};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender, TrySendError},
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub(crate) enum Request {
    Refresh,
    Preview(String),
    Execute(DesktopAction),
}
pub(crate) enum Event {
    Snapshot(Result<Box<DesktopSnapshot>, String>),
    Result(Result<String, String>),
    Preview(String, Result<crate::ImportPreview, String>),
    Imported(Result<String, String>),
    LayoutSaved(String, Result<String, String>),
}

pub(crate) struct Bridge {
    commands: SyncSender<Request>,
    pub events: Receiver<Event>,
    stop: Arc<AtomicBool>,
    refresh_pending: Arc<AtomicBool>,
}

impl Bridge {
    pub fn send(&self, action: DesktopAction) -> Result<(), String> {
        self.commands
            .try_send(Request::Execute(action))
            .map_err(|e| match e {
                TrySendError::Full(_) => {
                    "Command queue is full; retry after pending operations finish".into()
                }
                TrySendError::Disconnected(_) => "Application worker stopped".into(),
            })
    }
    pub fn preview(&self, source: String) -> Result<(), String> {
        self.commands
            .try_send(Request::Preview(source))
            .map_err(|_| "Anteprima in coda: riprova".into())
    }
    pub fn refresh(&self) {
        if !self.refresh_pending.swap(true, Ordering::AcqRel)
            && self.commands.try_send(Request::Refresh).is_err()
        {
            self.refresh_pending.store(false, Ordering::Release);
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

pub(crate) fn spawn(
    mut backend: Box<dyn DesktopBackend>,
) -> Result<(Bridge, JoinHandle<()>), String> {
    let (commands, requests) = mpsc::sync_channel(32);
    let (events_tx, events) = mpsc::sync_channel(32);
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();
    let refresh_pending = Arc::new(AtomicBool::new(false));
    let worker_refresh_pending = refresh_pending.clone();
    let join = thread::Builder::new()
        .name("burstpeer-desktop-service".into())
        .spawn(move || {
            loop {
                let incoming = if worker_stop.load(Ordering::Acquire) {
                    match requests.try_recv() {
                        Ok(r) => Ok(r),
                        Err(_) => break,
                    }
                } else {
                    requests.recv_timeout(Duration::from_millis(100))
                };
                let request = match incoming {
                    Ok(r) => r,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let event = match request {
                    Request::Preview(source) => {
                        let result = backend.preview(&source);
                        Event::Preview(source, result)
                    }
                    Request::Refresh => {
                        let snapshot = backend.snapshot().map(Box::new);
                        worker_refresh_pending.store(false, Ordering::Release);
                        Event::Snapshot(snapshot)
                    }
                    Request::Execute(action) => {
                        let import = matches!(action, DesktopAction::ImportReviewed { .. });
                        let layout = match &action {
                            DesktopAction::SaveLayout { value } => Some(value.clone()),
                            _ => None,
                        };
                        let result = backend.execute(action);
                        if let Some(value) = layout {
                            Event::LayoutSaved(value, result)
                        } else if import {
                            Event::Imported(result)
                        } else {
                            Event::Result(result)
                        }
                    }
                };
                // A result is never silently discarded. Queue pressure stays off the render thread.
                let mut pending = event;
                loop {
                    match events_tx.try_send(pending) {
                        Ok(()) => break,
                        Err(TrySendError::Full(event)) => {
                            if worker_stop.load(Ordering::Acquire) {
                                break;
                            }
                            pending = event;
                            thread::park_timeout(Duration::from_millis(10));
                        }
                        Err(TrySendError::Disconnected(_)) => break,
                    }
                }
            }
            let _ = backend.execute(DesktopAction::Shutdown);
        })
        .map_err(|e| format!("Cannot start application worker: {e}"))?;
    Ok((
        Bridge {
            commands,
            events,
            stop,
            refresh_pending,
        },
        join,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_drains_the_last_layout_save_before_shutdown() {
        struct Recording(Arc<std::sync::Mutex<Vec<DesktopAction>>>);
        impl DesktopBackend for Recording {
            fn snapshot(&mut self) -> Result<DesktopSnapshot, String> {
                Ok(Default::default())
            }
            fn execute(&mut self, action: DesktopAction) -> Result<String, String> {
                self.0.lock().unwrap().push(action);
                Ok(String::new())
            }
        }
        let actions = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (bridge, join) = spawn(Box::new(Recording(actions.clone()))).unwrap();
        bridge
            .send(DesktopAction::SaveLayout {
                value: "last layout".into(),
            })
            .unwrap();
        drop(bridge);
        join.join().unwrap();
        let actions = actions.lock().unwrap();
        assert_eq!(
            actions[0],
            DesktopAction::SaveLayout {
                value: "last layout".into()
            }
        );
        assert_eq!(actions.last(), Some(&DesktopAction::Shutdown));
    }

    #[test]
    fn slow_snapshot_coalesces_refreshes_and_keeps_actions_responsive() {
        struct Slow {
            started: mpsc::Sender<()>,
            release: mpsc::Receiver<()>,
            calls: Arc<std::sync::atomic::AtomicUsize>,
        }
        impl DesktopBackend for Slow {
            fn snapshot(&mut self) -> Result<DesktopSnapshot, String> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                self.started.send(()).unwrap();
                self.release.recv_timeout(Duration::from_secs(2)).unwrap();
                Ok(Default::default())
            }
            fn execute(&mut self, _: DesktopAction) -> Result<String, String> {
                Ok("action applied".into())
            }
        }
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (bridge, join) = spawn(Box::new(Slow {
            started: started_tx,
            release: release_rx,
            calls: calls.clone(),
        }))
        .unwrap();
        bridge.refresh();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        for _ in 0..500 {
            bridge.refresh();
        }
        bridge
            .send(DesktopAction::Stop { torrent_id: 1 })
            .expect("refresh requests must not fill the command queue");
        release_tx.send(()).unwrap();
        assert!(matches!(
            bridge.events.recv_timeout(Duration::from_secs(2)).unwrap(),
            Event::Snapshot(Ok(_))
        ));
        assert!(matches!(
            bridge.events.recv_timeout(Duration::from_secs(2)).unwrap(),
            Event::Result(Ok(_))
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        drop(bridge);
        join.join().unwrap();
    }
    struct FaultBackend;
    impl DesktopBackend for FaultBackend {
        fn snapshot(&mut self) -> Result<DesktopSnapshot, String> {
            Err("source unavailable".into())
        }
        fn execute(&mut self, _: DesktopAction) -> Result<String, String> {
            Err("unsupported action".into())
        }
    }
    #[test]
    fn failures_are_reported_without_opening_a_window() {
        let (bridge, join) = spawn(Box::new(FaultBackend)).unwrap();
        bridge.refresh();
        match bridge.events.recv_timeout(Duration::from_secs(2)).unwrap() {
            Event::Snapshot(Err(s)) => assert_eq!(s, "source unavailable"),
            _ => panic!("missing snapshot error"),
        }
        bridge.send(DesktopAction::Start { torrent_id: 1 }).unwrap();
        match bridge.events.recv_timeout(Duration::from_secs(2)).unwrap() {
            Event::Result(Err(s)) => assert_eq!(s, "unsupported action"),
            _ => panic!("missing command error"),
        }
        drop(bridge);
        join.join().unwrap();
    }
}
