//! Reads the notifications of other apps through Windows' own listener, on its own thread.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notification {
    pub id: u32,
    pub app: String,
    /// App user model id. Empty when Windows does not tell which app it is.
    pub app_id: String,
    pub title: String,
    pub body: String,
    /// Arrival, in 100 ns steps since 1601 (UTC), like a FILETIME.
    pub time: i64,
}

fn newest_first(list: &mut [Notification]) {
    list.sort_by_key(|n| std::cmp::Reverse((n.time, n.id)));
}

/// One stack per app from a list sorted newest first: the stacks keep that order too.
/// Those of unknown apps stay apart, or removing a stack could remove what another app sent.
pub fn by_app(list: &[Notification]) -> Vec<Vec<&Notification>> {
    let mut stacks: Vec<Vec<&Notification>> = Vec::new();
    for n in list {
        match stacks
            .iter_mut()
            .find(|s| s[0].app_id == n.app_id && !n.app_id.is_empty())
        {
            Some(stack) => stack.push(n),
            None => stacks.push(vec![n]),
        }
    }
    stacks
}

/// Ids that were not there at the previous reading. The first reading (`None`) announces nothing.
fn arrivals(known: Option<&[u32]>, list: &[Notification]) -> Vec<u32> {
    let Some(known) = known else {
        return Vec::new();
    };
    let ids = list.iter().map(|n| n.id);
    ids.filter(|id| !known.contains(id)).collect()
}

/// The first text is the title, the others are the body.
fn title_and_body(texts: Vec<String>) -> (String, String) {
    let mut texts = texts.into_iter().filter(|t| !t.trim().is_empty());
    let title = texts.next().unwrap_or_default();
    (title, texts.collect::<Vec<_>>().join("\n"))
}

#[cfg(windows)]
pub use win::{Access, Board, Notifications, State, board, probe, watch};

#[cfg(windows)]
mod win {
    use super::*;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::Management::*;
    use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};
    use windows::Win32::System::WinRT::*;
    use windows::core::{HRESULT, Result};

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub enum Access {
        /// The user has not answered yet, or closed the question.
        #[default]
        Undecided,
        Allowed,
        /// The list can be read, but Windows refuses to signal changes, as reported for an app
        /// without package identity (0x80070490). Call `refresh` when the list is about to be seen.
        AllowedWithoutEvents(HRESULT),
        /// Only the Windows settings can undo this. Call `refresh` afterwards.
        Denied,
        Unavailable(HRESULT),
    }

    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct State {
        pub access: Access,
        /// Newest first.
        pub list: Vec<Notification>,
    }

    enum Msg {
        Read,
        Remove(Vec<u32>),
        Stop,
    }

    /// The notifications of the island, for the bar, which lives on another thread.
    #[derive(Clone)]
    pub struct Board {
        state: Arc<Mutex<State>>,
        tx: Sender<Msg>,
    }

    impl Board {
        pub fn state(&self) -> State {
            self.state.lock().unwrap().clone()
        }

        pub fn refresh(&self) {
            let _ = self.tx.send(Msg::Read);
        }

        pub fn remove(&self, ids: Vec<u32>) {
            let _ = self.tx.send(Msg::Remove(ids));
        }
    }

    type Watcher = Box<dyn Fn() + Send>;
    static BOARD: Mutex<Option<Board>> = Mutex::new(None);
    static WATCHER: Mutex<Option<Watcher>> = Mutex::new(None);

    /// `None` while the island does not read notifications.
    pub fn board() -> Option<Board> {
        BOARD.lock().unwrap().clone()
    }

    /// Runs on the notifications thread after each change of the board.
    pub fn watch(watcher: Option<Watcher>) {
        *WATCHER.lock().unwrap() = watcher;
    }

    pub struct Notifications {
        pub state: Arc<Mutex<State>>,
        tx: Sender<Msg>,
    }

    impl Notifications {
        /// Call it from the UI thread: Windows may ask the user for permission.
        /// `notify` runs on the notifications thread after each change, with the ids that are new.
        pub fn start(notify: impl Fn(&[u32]) + Send + 'static) -> Notifications {
            let (tx, rx) = channel();
            let state = Arc::new(Mutex::new(State::default()));
            let (shared, events) = (state.clone(), tx.clone());
            let asked = UserNotificationListener::Current()
                .and_then(|listener| listener.RequestAccessAsync());
            std::thread::spawn(move || {
                let ready = init().and(asked).and_then(|answer| {
                    answer.join()?;
                    // A listener only works on the thread that got it (0x8001010E elsewhere).
                    UserNotificationListener::Current()
                });
                match ready {
                    Ok(listener) => run(&listener, &shared, events, rx, notify),
                    Err(e) => {
                        shared.lock().unwrap().access = Access::Unavailable(e.code());
                        notify(&[]);
                    }
                }
            });
            *BOARD.lock().unwrap() = Some(Board {
                state: state.clone(),
                tx: tx.clone(),
            });
            Notifications { state, tx }
        }

        /// Reads the list and the permission again.
        pub fn refresh(&self) {
            let _ = self.tx.send(Msg::Read);
        }

        /// Also removes it from the Windows notification centre.
        pub fn remove(&self, id: u32) {
            let _ = self.tx.send(Msg::Remove(vec![id]));
        }

        pub fn remove_app(&self, app_id: &str) {
            let state = self.state.lock().unwrap();
            let of_app = state.list.iter().filter(|n| n.app_id == app_id);
            let _ = self.tx.send(Msg::Remove(of_app.map(|n| n.id).collect()));
        }
    }

    impl Drop for Notifications {
        fn drop(&mut self) {
            let _ = self.tx.send(Msg::Stop);
            *BOARD.lock().unwrap() = None;
        }
    }

    fn init() -> Result<()> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
    }

    fn run(
        listener: &UserNotificationListener,
        shared: &Mutex<State>,
        tx: Sender<Msg>,
        rx: Receiver<Msg>,
        notify: impl Fn(&[u32]),
    ) {
        let mut subscribed = None;
        let mut known: Option<Vec<u32>> = None;
        let mut removed = Vec::new();
        loop {
            // Subscribes before reading, so that no change falls in between.
            let access = access(listener, &mut subscribed, &tx);
            let read = match access {
                Access::Allowed | Access::AllowedWithoutEvents(_) => read_all(listener).map(Some),
                _ => Ok(None),
            };
            let (access, list) = match read {
                Ok(list) => (access, list),
                Err(e) => (Access::Unavailable(e.code()), None),
            };
            // After a time without access, what is there again is not new.
            let new = list
                .as_ref()
                .map_or(Vec::new(), |l| arrivals(known.as_deref(), l));
            known = list.as_ref().map(|l| l.iter().map(|n| n.id).collect());
            let mut list = list.unwrap_or_default();
            // Windows may still list for a moment what was just removed.
            list.retain(|n| !removed.contains(&n.id));
            let next = State { access, list };
            let changed = *shared.lock().unwrap() != next;
            if changed {
                *shared.lock().unwrap() = next;
                notify(&new);
                if let Some(watcher) = &*WATCHER.lock().unwrap() {
                    watcher();
                }
            }

            let Ok(first) = rx.recv() else {
                return;
            };
            removed.clear();
            // A burst of events needs one reading only.
            for msg in std::iter::once(first).chain(rx.try_iter()) {
                match msg {
                    Msg::Read => {}
                    // One that is already gone, or refused, shows its true state at the next reading.
                    Msg::Remove(ids) => removed.extend(
                        ids.into_iter()
                            .filter(|id| listener.RemoveNotification(*id).is_ok()),
                    ),
                    Msg::Stop => {
                        if let Some(token) = subscribed {
                            let _ = listener.RemoveNotificationChanged(token);
                        }
                        return;
                    }
                }
            }
        }
    }

    fn access(
        listener: &UserNotificationListener,
        subscribed: &mut Option<i64>,
        tx: &Sender<Msg>,
    ) -> Access {
        match listener.GetAccessStatus() {
            Ok(UserNotificationListenerAccessStatus::Allowed) => {
                if subscribed.is_none() {
                    match subscribe(listener, tx.clone()) {
                        Ok(token) => *subscribed = Some(token),
                        Err(e) => return Access::AllowedWithoutEvents(e.code()),
                    }
                }
                Access::Allowed
            }
            Ok(UserNotificationListenerAccessStatus::Denied) => Access::Denied,
            Ok(_) => Access::Undecided,
            Err(e) => Access::Unavailable(e.code()),
        }
    }

    fn subscribe(listener: &UserNotificationListener, tx: Sender<Msg>) -> Result<i64> {
        listener.NotificationChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx.send(Msg::Read);
            Ok(())
        }))
    }

    fn read_all(listener: &UserNotificationListener) -> Result<Vec<Notification>> {
        let found = listener
            .GetNotificationsAsync(NotificationKinds::Toast)?
            .join()?;
        // One that disappears while being read is left out.
        let mut list: Vec<_> = found.into_iter().filter_map(|n| read(&n).ok()).collect();
        newest_first(&mut list);
        Ok(list)
    }

    fn read(n: &windows::UI::Notifications::UserNotification) -> Result<Notification> {
        let info = n.AppInfo();
        let app_id = info.as_ref().ok().and_then(|i| i.AppUserModelId().ok());
        let app = info.and_then(|i| i.DisplayInfo()?.DisplayName());
        let (title, body) = title_and_body(read_texts(n).unwrap_or_default());
        Ok(Notification {
            id: n.Id()?,
            app: app.unwrap_or_default().to_string_lossy(),
            app_id: app_id.unwrap_or_default().to_string_lossy(),
            title,
            body,
            time: n.CreationTime()?.universal_time,
        })
    }

    fn read_texts(n: &windows::UI::Notifications::UserNotification) -> Result<Vec<String>> {
        let visual = n.Notification()?.Visual()?;
        let binding = visual.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
        let texts = binding.GetTextElements()?.into_iter();
        Ok(texts
            .filter_map(|t| Some(t.Text().ok()?.to_string_lossy()))
            .collect())
    }

    /// `--probe-notifications`: logs what Windows allows this exe to do, never what it reads.
    pub fn probe() {
        let log = |line: String| crate::log(&format!("notifications probe: {line}"));
        // Same kind of thread as the island's, which is where `start` asks.
        log(format!(
            "init {:?}",
            code(&unsafe { RoInitialize(RO_INIT_SINGLETHREADED) })
        ));
        let listener = match UserNotificationListener::Current() {
            Ok(listener) => listener,
            Err(e) => return log(format!("no listener {:?}", e.code())),
        };
        let status = |step: &str| {
            let status = listener.GetAccessStatus();
            log(format!("{step} {:?} {:?}", code(&status), status.ok()));
        };
        status("status before");
        let asked = listener.RequestAccessAsync();
        log(format!("request call {:?}", code(&asked)));
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = init();
            if let Ok(asked) = asked {
                let answer = asked.join();
                let _ = tx.send(format!("request {:?} {:?}", code(&answer), answer.ok()));
            }
            let count = UserNotificationListener::Current()
                .and_then(|l| l.GetNotificationsAsync(NotificationKinds::Toast))
                .and_then(|found| found.join()?.Size());
            let _ = tx.send(format!("read {:?} count {:?}", code(&count), count.ok()));
        });
        // Windows may show a question that nobody answers.
        loop {
            match rx.recv_timeout(Duration::from_secs(60)) {
                Ok(line) => log(line),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => {
                    log("no answer after 60 s".into());
                    break;
                }
            }
        }
        status("status after");
        let event = subscribe(&listener, channel().0);
        log(format!("event {:?}", code(&event)));
        if let Ok(token) = event {
            let _ = listener.RemoveNotificationChanged(token);
        }
        log("done".into());
    }

    fn code<T>(result: &Result<T>) -> HRESULT {
        result.as_ref().err().map_or(HRESULT(0), |e| e.code())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(app_id: &str, id: u32, time: i64) -> Notification {
        Notification {
            id,
            app_id: app_id.into(),
            time,
            ..Default::default()
        }
    }

    #[test]
    fn stacks_by_app_newest_first() {
        let mut list = vec![
            from("mail", 1, 10),
            from("chat", 2, 30),
            from("mail", 3, 40),
            from("chat", 4, 30),
        ];
        newest_first(&mut list);
        let stacks: Vec<Vec<u32>> = by_app(&list)
            .iter()
            .map(|s| s.iter().map(|n| n.id).collect())
            .collect();
        assert_eq!(stacks, [vec![3, 1], vec![4, 2]]);
        assert!(by_app(&[]).is_empty());
        assert_eq!(by_app(&[from("", 1, 2), from("", 2, 1)]).len(), 2);
    }

    #[test]
    fn announces_only_what_came_after_the_start() {
        let list = [from("a", 7, 2), from("a", 5, 1)];
        assert!(arrivals(None, &list).is_empty());
        assert_eq!(arrivals(Some(&[]), &list), [7, 5]);
        assert_eq!(arrivals(Some(&[5, 6]), &list), [7]);
        assert!(arrivals(Some(&[5, 7]), &list).is_empty());
    }

    #[test]
    fn splits_title_and_body() {
        let split = |t: &[&str]| title_and_body(t.iter().map(|s| s.to_string()).collect());
        assert_eq!(split(&[]), (String::new(), String::new()));
        assert_eq!(split(&["Hi"]), ("Hi".into(), String::new()));
        assert_eq!(
            split(&["", "Hi", " ", "a", "b"]),
            ("Hi".into(), "a\nb".into())
        );
    }
}
