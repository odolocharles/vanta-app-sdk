use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

type Listener = Arc<dyn Fn(&dyn Any) + Send + Sync>;

struct EventEntry {
    id: u64,
    callback: Listener,
}

#[derive(Default)]
struct EventBusInner {
    next_id: u64,
    listeners: HashMap<TypeId, Vec<EventEntry>>,
}

/// A typed, thread-safe event dispatcher.
#[derive(Clone, Default)]
pub struct EventBus {
    inner: Arc<Mutex<EventBusInner>>,
}

impl std::fmt::Debug for EventBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventBus")
            .field("listener_types", &self.listener_type_count())
            .finish()
    }
}

/// Identifies a listener so it can be unsubscribed.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Subscription {
    id: u64,
    event_type: TypeId,
}

impl EventBus {
    pub fn new() -> Self {
        Self::default()
    }

    /// Subscribe to a concrete event type.
    pub fn subscribe<T, F>(&self, callback: F) -> Subscription
    where
        T: Any + Send + Sync + 'static,
        F: Fn(&T) + Send + Sync + 'static,
    {
        let mut inner = self.inner.lock().expect("event bus lock poisoned");
        inner.next_id = inner.next_id.wrapping_add(1);
        let id = inner.next_id;

        let wrapped: Listener = Arc::new(move |event| {
            if let Some(event) = event.downcast_ref::<T>() {
                callback(event);
            }
        });

        inner
            .listeners
            .entry(TypeId::of::<T>())
            .or_default()
            .push(EventEntry {
                id,
                callback: wrapped,
            });

        Subscription {
            id,
            event_type: TypeId::of::<T>(),
        }
    }

    /// Remove a listener. Returns true if it existed.
    pub fn unsubscribe(&self, subscription: Subscription) -> bool {
        let mut inner = self.inner.lock().expect("event bus lock poisoned");

        let Some(listeners) = inner.listeners.get_mut(&subscription.event_type) else {
            return false;
        };

        let previous_len = listeners.len();
        listeners.retain(|entry| entry.id != subscription.id);
        let removed = listeners.len() != previous_len;

        if listeners.is_empty() {
            inner.listeners.remove(&subscription.event_type);
        }

        removed
    }

    /// Dispatch an event to all current subscribers.
    ///
    /// Listener callbacks are invoked after releasing the internal lock,
    /// so callbacks may safely subscribe or unsubscribe.
    pub fn dispatch<T>(&self, event: T)
    where
        T: Any + Send + Sync + 'static,
    {
        let callbacks: Vec<Listener> = {
            let inner = self.inner.lock().expect("event bus lock poisoned");

            inner
                .listeners
                .get(&TypeId::of::<T>())
                .map(|listeners| {
                    listeners
                        .iter()
                        .map(|entry| Arc::clone(&entry.callback))
                        .collect()
                })
                .unwrap_or_default()
        };

        for callback in callbacks {
            callback(&event);
        }
    }

    /// Number of event types currently registered.
    fn listener_type_count(&self) -> usize {
        self.inner
            .lock()
            .expect("event bus lock poisoned")
            .listeners
            .len()
    }

    /// Number of listeners currently registered for an event type.
    pub fn listener_count<T: Any + Send + Sync + 'static>(&self) -> usize {
        let inner = self.inner.lock().expect("event bus lock poisoned");
        inner.listeners.get(&TypeId::of::<T>()).map_or(0, Vec::len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Debug)]
    struct TestEvent(usize);

    #[derive(Debug)]
    struct OtherEvent;

    #[test]
    fn dispatch_reaches_multiple_subscribers() {
        let bus = EventBus::new();
        let total = Arc::new(AtomicUsize::new(0));

        let first = Arc::clone(&total);
        bus.subscribe::<TestEvent, _>(move |event| {
            first.fetch_add(event.0, Ordering::SeqCst);
        });

        let second = Arc::clone(&total);
        bus.subscribe::<TestEvent, _>(move |event| {
            second.fetch_add(event.0 * 2, Ordering::SeqCst);
        });

        bus.dispatch(TestEvent(5));
        assert_eq!(total.load(Ordering::SeqCst), 15);
    }

    #[test]
    fn event_types_are_isolated() {
        let bus = EventBus::new();
        let called = Arc::new(AtomicUsize::new(0));

        let count = Arc::clone(&called);
        bus.subscribe::<TestEvent, _>(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        });

        bus.dispatch(OtherEvent);
        assert_eq!(called.load(Ordering::SeqCst), 0);

        bus.dispatch(TestEvent(1));
        assert_eq!(called.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn unsubscribe_removes_listener() {
        let bus = EventBus::new();
        let called = Arc::new(AtomicUsize::new(0));

        let count = Arc::clone(&called);
        let subscription = bus.subscribe::<TestEvent, _>(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        });

        assert_eq!(bus.listener_count::<TestEvent>(), 1);
        assert!(bus.unsubscribe(subscription));
        assert!(!bus.unsubscribe(subscription));

        bus.dispatch(TestEvent(1));
        assert_eq!(called.load(Ordering::SeqCst), 0);
        assert_eq!(bus.listener_count::<TestEvent>(), 0);
    }

    #[test]
    fn callbacks_can_unsubscribe_without_deadlock() {
        let bus = EventBus::new();
        let bus_clone = bus.clone();
        let handle_slot = Arc::new(Mutex::new(None::<Subscription>));
        let slot = Arc::clone(&handle_slot);

        let subscription = bus.subscribe::<TestEvent, _>(move |_| {
            if let Some(handle) = *slot.lock().unwrap() {
                bus_clone.unsubscribe(handle);
            }
        });

        *handle_slot.lock().unwrap() = Some(subscription);
        bus.dispatch(TestEvent(1));
        assert_eq!(bus.listener_count::<TestEvent>(), 0);
    }

    #[test]
    fn cloned_bus_shares_subscriptions() {
        let bus = EventBus::new();
        let clone = bus.clone();

        let called = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&called);

        clone.subscribe::<TestEvent, _>(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        });

        bus.dispatch(TestEvent(1));
        assert_eq!(called.load(Ordering::SeqCst), 1);
    }
}
