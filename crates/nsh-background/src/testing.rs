use std::sync::{Arc, Mutex};

use crate::backend::TaskEvent;

pub(crate) type Recording = (
    Arc<Mutex<Vec<TaskEvent>>>,
    Arc<dyn Fn(TaskEvent) + Send + Sync>,
);

pub(crate) fn recording() -> Recording {
    let events: Arc<Mutex<Vec<TaskEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    (
        events,
        Arc::new(move |event: TaskEvent| {
            sink.lock().unwrap().push(event);
        }),
    )
}

pub(crate) async fn settle() {
    for _ in 0..4 {
        tokio::task::yield_now().await;
    }
}
