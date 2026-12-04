//! What each route asked of a request: every name of its body or its query string a handler read, whether the request
//! gave it or not. The schema document is kept by hand, so a field a route reads and the document never declares
//! would be one the page's types don't know of; the served suites walk every route and hold each name asked here to
//! what the document declares (tests/api/test_http_asked_names.py).
//!
//! Only a test build records anything: the `asked` feature, which `mm-served` turns on and `mailmind-server` never
//! does. Without it each function here is nothing, so a person's build pays for none of it.
//!
//! A name is recorded against the request being answered: the one `within` scopes on the task answering it, which a
//! `Posted`, a `Fields` or a `Query` keeps from where it was read (`here`) and `routes::run` carries onto the blocking
//! pool (`Here::carried`). A name read inside another field's value (`inside`) is recorded as `outer.name`.

#[cfg(not(feature = "asked"))]
use std::future::Future;

#[cfg(feature = "asked")]
pub use recording::{Here, ask, here, inside, taken, within};

/// Where a name was asked: a POST's body, or a query string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Body,
    Query,
}

impl Part {
    /// The word the line protocol says it in.
    pub fn word(self) -> &'static str {
        match self {
            Part::Body => "body",
            Part::Query => "query",
        }
    }
}

/// The request being answered, if any is: kept by what reads a request, so a name it is asked later, on another
/// thread, is still that request's.
#[cfg(not(feature = "asked"))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Here;

#[cfg(not(feature = "asked"))]
impl Here {
    #[inline(always)]
    pub fn ask(&self, _part: Part, _name: &str) {}

    #[inline(always)]
    pub fn carried<R>(&self, work: impl FnOnce() -> R) -> R {
        work()
    }
}

/// The request `answering` answers, `method` to `path`, as what its names are asked of.
#[cfg(not(feature = "asked"))]
#[inline(always)]
pub fn within<F: Future>(_method: &str, _path: &str, answering: F) -> F {
    answering
}

/// The request being answered here, if any is.
#[cfg(not(feature = "asked"))]
#[inline(always)]
pub fn here() -> Here {
    Here
}

/// `name` read of the request being answered here.
#[cfg(not(feature = "asked"))]
#[inline(always)]
pub fn ask(_part: Part, _name: &str) {}

/// `work`, reading what `name` holds: a name it asks is `name.<it>`.
#[cfg(not(feature = "asked"))]
#[inline(always)]
pub fn inside<R>(_name: &str, work: impl FnOnce() -> R) -> R {
    work()
}

#[cfg(feature = "asked")]
mod recording {
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::future::Future;
    use std::sync::{Arc, Mutex, PoisonError};

    use super::Part;

    /// A request: its method and its path.
    type Route = Arc<(String, String)>;
    /// One name asked: the request's method and path, where the name was, and the name.
    type Asked = (String, String, Part, String);

    tokio::task_local! {
        static ROUTE: Route;
    }

    thread_local! {
        /// The request a blocking thread is working for (`Here::carried`).
        static ON_THREAD: RefCell<Option<Route>> = const { RefCell::new(None) };
        /// The fields whose values are being read, outermost first (`inside`).
        static OUTER: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    static ASKED: Mutex<BTreeSet<Asked>> = Mutex::new(BTreeSet::new());

    #[derive(Clone, Debug, Default)]
    pub struct Here(Option<Route>);

    /// Every `Here` is alike: a request read is the same whichever request read it.
    impl PartialEq for Here {
        fn eq(&self, _other: &Here) -> bool {
            true
        }
    }

    impl Eq for Here {}

    impl Here {
        pub fn ask(&self, part: Part, name: &str) {
            let Some(route) = self.0.clone().or_else(current) else { return };
            let named = OUTER.with(|outer| {
                let outer = outer.borrow();
                outer.iter().map(|o| format!("{o}.")).collect::<String>() + name
            });
            let (method, path) = (route.0.clone(), route.1.clone());
            ASKED.lock().unwrap_or_else(PoisonError::into_inner).insert((method, path, part, named));
        }

        pub fn carried<R>(&self, work: impl FnOnce() -> R) -> R {
            let _back = Back(ON_THREAD.with(|on| on.replace(self.0.clone())));
            work()
        }
    }

    /// The request a thread worked for before, back once the work is done, a panic's unwinding included.
    struct Back(Option<Route>);

    impl Drop for Back {
        fn drop(&mut self) {
            ON_THREAD.with(|on| *on.borrow_mut() = self.0.take());
        }
    }

    /// The field whose value was being read, let go once its reading is done, a panic's unwinding included.
    struct Out;

    impl Drop for Out {
        fn drop(&mut self) {
            OUTER.with(|outer| outer.borrow_mut().pop());
        }
    }

    fn current() -> Option<Route> {
        ON_THREAD.with(|on| on.borrow().clone()).or_else(|| ROUTE.try_with(Route::clone).ok())
    }

    pub fn within<F: Future>(method: &str, path: &str, answering: F) -> impl Future<Output = F::Output> {
        ROUTE.scope(Arc::new((method.to_owned(), path.to_owned())), answering)
    }

    pub fn here() -> Here {
        Here(current())
    }

    pub fn ask(part: Part, name: &str) {
        here().ask(part, name);
    }

    pub fn inside<R>(name: &str, work: impl FnOnce() -> R) -> R {
        OUTER.with(|outer| outer.borrow_mut().push(name.to_owned()));
        let _out = Out;
        work()
    }

    /// Every name asked since the last call, in order, as (method, path, where, name), and none kept.
    pub fn taken() -> Vec<(String, String, &'static str, String)> {
        let asked = std::mem::take(&mut *ASKED.lock().unwrap_or_else(PoisonError::into_inner));
        asked.into_iter().map(|(method, path, part, name)| (method, path, part.word(), name)).collect()
    }
}
