//! One watch across the cluster that every kind's reconciler shares, such
//! as the watch of Secrets. Each reconciler that watched such a kind on its
//! own listed every object of it when its template was accepted, and the API
//! server charges a list by how many objects of the kind it holds, whatever
//! the label selector: with many templates accepted at once, those lists
//! queued the controller's other requests behind them, the template's own
//! status among them. A shared watch lists once.

use std::sync::{Arc, Mutex};

use futures::{Stream, StreamExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::watching::Failures;

/// The objects one watch sees, each sent to every subscriber. The watch
/// stops when the `Fanout` is dropped.
pub(crate) struct Fanout<K> {
    subscribers: Arc<Mutex<Vec<mpsc::UnboundedSender<Arc<K>>>>>,
    task: JoinHandle<()>,
}

impl<K> Drop for Fanout<K> {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl<K: Send + Sync + 'static> Fanout<K> {
    /// Follows `objects`, the objects a watch touches, until the process
    /// ends; `what` names the watch in the logs.
    pub(crate) fn start<E: std::fmt::Display + Send + 'static>(
        what: &'static str,
        objects: impl Stream<Item = Result<K, E>> + Send + 'static,
    ) -> Fanout<K> {
        let subscribers: Arc<Mutex<Vec<mpsc::UnboundedSender<Arc<K>>>>> = Arc::default();
        let senders = subscribers.clone();
        let task = tokio::spawn(async move {
            let mut objects = std::pin::pin!(objects);
            let mut failures = Failures::new(what);
            while let Some(object) = objects.next().await {
                match object {
                    Ok(object) => {
                        failures.worked();
                        let object = Arc::new(object);
                        senders
                            .lock()
                            .expect("the subscribers lock")
                            .retain(|s| s.send(object.clone()).is_ok());
                    }
                    Err(error) => failures.failed(&error),
                }
            }
        });
        Fanout { subscribers, task }
    }

    /// The objects the watch touches from now on, until the stream is
    /// dropped. Nothing is lost while it lags behind.
    pub(crate) fn subscribe(&self) -> impl Stream<Item = Arc<K>> + Send + use<K> {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.subscribers
            .lock()
            .expect("the subscribers lock")
            .push(sender);
        futures::stream::unfold(receiver, |mut rx| async move {
            rx.recv().await.map(|object| (object, rx))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_subscriber_gets_each_object_from_when_it_subscribed() {
        let (tx, rx) = mpsc::unbounded_channel::<Result<u32, String>>();
        let objects =
            futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|o| (o, rx)) });
        let fanout = Fanout::start("watching numbers", objects);
        let mut first = Box::pin(fanout.subscribe());
        tx.send(Ok(1)).expect("send");
        assert_eq!(*first.next().await.expect("1"), 1);
        let mut second = Box::pin(fanout.subscribe());
        tx.send(Err("a watch error".to_owned())).expect("send");
        tx.send(Ok(2)).expect("send");
        assert_eq!(*first.next().await.expect("2"), 2);
        assert_eq!(*second.next().await.expect("2"), 2);
        // A subscriber dropped is let go; the others still get objects.
        drop(first);
        tx.send(Ok(3)).expect("send");
        assert_eq!(*second.next().await.expect("3"), 3);
        assert_eq!(fanout.subscribers.lock().expect("lock").len(), 1);
    }
}
