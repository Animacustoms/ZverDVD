use super::*;

const MS: Duration = Duration::from_millis(1);

fn look(ran_us: u64, ready: bool) -> Look {
    Look { base: 0, current: 1, ran: ran_us * 1000, ready }
}

/// A watch over one place, each look 2 ms after the last; the lines it said.
struct Stand {
    place: [Place; 1],
    watch: Watch,
    now: Instant,
    said: Vec<String>,
}

impl Stand {
    fn new() -> Self {
        Self { place: [Place::NEW], watch: Watch::new(), now: Instant::now(), said: Vec::new() }
    }

    fn look(&mut self, answer: Option<Look>) {
        self.now += TICK;
        self.watch.look(&self.place, self.now, |port| { assert_eq!(port, 77); answer }, |line| self.said.push(line));
    }

    fn wait(&self, threads: u32) {
        self.place[0].waiting.store(threads, Relaxed);
    }
}

/// Priorities by port as a test keeps them: what each has, whether it was lifted, and which threads are gone.
#[derive(Default)]
struct Kept {
    had: std::cell::RefCell<std::collections::BTreeMap<u64, u64>>,
    gone: Cell<bool>,
    asked: Cell<[u32; 2]>,
}

const AT_LIFT: u64 = 1000;

impl Levels for &Kept {
    fn lift(&self, port: u64) -> Option<u64> {
        let [lifts, backs] = self.asked.get();
        self.asked.set([lifts + 1, backs]);
        (!self.gone.get()).then(|| self.had.borrow_mut().insert(port, AT_LIFT).unwrap())
    }
    fn give_back(&self, port: u64, had: u64) -> Option<bool> {
        let [lifts, backs] = self.asked.get();
        self.asked.set([lifts, backs + 1]);
        let mut all = self.had.borrow_mut();
        let mine = !self.gone.get() && all[&port] == AT_LIFT;
        if mine {
            all.insert(port, had);
        }
        (!self.gone.get()).then_some(mine)
    }
}

fn no_core(place: &Place, base: u32) -> Watched {
    let now = Instant::now();
    let look = Look { base, ..look(0, true) };
    Watched { hold: place.held().unwrap(), since: now, until: now, first: look, last: look, looks: Looks { no_core: 1, ..Looks::default() }, no_core: true }
}

/// Lifted while it holds and has no core, once; given back when the hold is over, whoever holds next.
#[test]
fn a_holder_without_a_core_is_lifted_until_it_lets_go() {
    let kept = Kept::default();
    kept.had.borrow_mut().extend([(77, 5), (78, 6)]);
    let places = [Place::NEW, Place::NEW];
    places[0].begin(77, 548, Who::Writing);
    let mut watched = [None; MOST];
    let mut said = Vec::new();
    let mut lifts = Lifts::new(&kept);
    let mut now = Instant::now();
    let mut turn = |lifts: &mut Lifts<&Kept>, watched: &_| {
        now += TICK;
        lifts.back(&places, || now);
        lifts.lift(&places, watched, || now);
        lifts.say(|line| said.push(line));
    };
    // It ran, or waits for something, or is as high already: left alone.
    watched[0] = Some(Watched { no_core: false, ..no_core(&places[0], 0) });
    turn(&mut lifts, &watched);
    watched[0] = Some(no_core(&places[0], LIFTED));
    turn(&mut lifts, &watched);
    assert_eq!(kept.asked.get(), [0, 0]);
    watched[0] = Some(no_core(&places[0], 0));
    // The same thread holds another part too: lifted once.
    places[1].begin(77, 548, Who::Writing);
    watched[1] = Some(no_core(&places[1], 0));
    turn(&mut lifts, &watched);
    turn(&mut lifts, &watched);
    assert_eq!((kept.asked.get(), kept.had.borrow()[&77]), ([1, 0], AT_LIFT));
    // It lets go of both, and another takes the part before the next look.
    places[0].end();
    places[1].end();
    places[0].begin(78, 9, Who::Take);
    watched = [None; MOST];
    turn(&mut lifts, &watched);
    assert_eq!((kept.asked.get(), kept.had.borrow()[&77], kept.had.borrow()[&78]), ([1, 1], 5, 6));
    assert_eq!((lifts.counts.lifted, lifts.counts.given_back, lifts.counts.longest), (1, 1, 2 * TICK));
    assert_eq!(said.len(), 1);
    assert!(
        said[0].contains(
            "thread 548 (writes said before) held part 0, ready but its time stood still, at priority 0; it was at 47 for 4.0 ms and has let go; it has again"
        ),
        "{}",
        said[0]
    );
}

/// One that does not let go though lifted is given back what it had after a time, and is not lifted again for that hold,
/// not for another part it holds either; for its next hold it is.
#[test]
fn a_holder_that_does_not_let_go_is_not_kept_lifted() {
    let kept = Kept::default();
    kept.had.borrow_mut().insert(77, 5);
    let places = [Place::NEW, Place::NEW];
    let mut watched = [None; MOST];
    for (part, place) in places.iter().enumerate() {
        place.begin(77, 1, Who::Take);
        watched[part] = Some(no_core(place, 0));
    }
    let mut lifts = Lifts::new(&kept);
    let began = Instant::now();
    let turn = |lifts: &mut Lifts<&Kept>, watched: &_, after: Duration| {
        lifts.back(&places, || began + after);
        lifts.lift(&places, watched, || began + after);
    };
    turn(&mut lifts, &watched, Duration::ZERO);
    turn(&mut lifts, &watched, LIFT_MOST - MS);
    assert_eq!((kept.asked.get(), kept.had.borrow()[&77], lifts.any()), ([1, 0], AT_LIFT, true));
    turn(&mut lifts, &watched, LIFT_MOST);
    assert_eq!((kept.asked.get(), kept.had.borrow()[&77], lifts.any()), ([1, 1], 5, false));
    turn(&mut lifts, &watched, 2 * LIFT_MOST);
    assert_eq!(kept.asked.get(), [1, 1]);
    assert_eq!((lifts.counts.stuck, lifts.counts.given_back, lifts.counts.longest), (1, 1, LIFT_MOST));
    let mut said = Vec::new();
    lifts.say(|line| said.push(line));
    assert!(said.len() == 1 && said[0].contains("for 100.0 ms and has NOT let go"), "{said:?}");
    for place in &places {
        place.end();
    }
    places[1].begin(77, 1, Who::Take);
    watched = [None; MOST];
    watched[1] = Some(no_core(&places[1], 0));
    turn(&mut lifts, &watched, 3 * LIFT_MOST);
    assert_eq!((kept.asked.get(), lifts.any()), ([2, 1], true));
}

/// The hold was over before the lift came: nobody is left lifted, not even until the next look.
#[test]
fn who_let_go_as_it_was_lifted_is_given_back_at_once() {
    struct LetsGo<'a>(&'a Place, &'a Kept);
    impl Levels for LetsGo<'_> {
        fn lift(&self, port: u64) -> Option<u64> {
            self.0.end();
            self.1.lift(port)
        }
        fn give_back(&self, port: u64, had: u64) -> Option<bool> {
            self.1.give_back(port, had)
        }
    }
    let kept = Kept::default();
    kept.had.borrow_mut().insert(77, 5);
    let places = [Place::NEW];
    places[0].begin(77, 1, Who::Take);
    let mut watched = [None; MOST];
    watched[0] = Some(no_core(&places[0], 0));
    let mut lifts = Lifts::new(LetsGo(&places[0], &kept));
    lifts.lift(&places, &watched, Instant::now);
    assert_eq!((kept.asked.get(), kept.had.borrow()[&77]), ([1, 1], 5));
    // And one known to have let go is not lifted at all.
    lifts.lift(&places, &watched, Instant::now);
    assert_eq!(kept.asked.get(), [1, 1]);
}

/// What another set meanwhile stays; one that ended is counted; and nobody stays lifted when the looking ends.
#[test]
fn only_what_was_lifted_is_given_back() {
    let kept = Kept::default();
    kept.had.borrow_mut().insert(77, 5);
    let places = [Place::NEW];
    let mut watched = [None; MOST];
    let mut lifts = Lifts::new(&kept);
    // (The same time at every turn: how long a lift lasts is another test's.)
    let now = Instant::now();
    for end in ["set", "gone", "looking ends"] {
        kept.had.borrow_mut().insert(77, 5);
        places[0].begin(77, 1, Who::Take);
        watched[0] = Some(no_core(&places[0], 0));
        lifts.lift(&places, &watched, || now);
        assert_eq!(kept.had.borrow()[&77], AT_LIFT, "{end}");
        match end {
            "set" => {
                kept.had.borrow_mut().insert(77, 9);
            }
            "gone" => kept.gone.set(true),
            _ => break,
        }
        places[0].end();
        lifts.back(&places, || now);
        assert_eq!(kept.had.borrow()[&77], if end == "set" { 9 } else { AT_LIFT }, "{end}");
        kept.gone.set(false);
    }
    let LiftCounts { lifted, given_back, changed, not_back, .. } = lifts.counts;
    assert_eq!((lifted, given_back, changed, not_back), (3, 0, 1, 1));
    drop(lifts);
    assert_eq!(kept.had.borrow()[&77], 5);
}

/// The bridge itself: lifted, given back what it had, what is set meanwhile left, and a thread that ended refused.
#[test]
fn the_bridge_lifts_a_thread_and_gives_back_what_it_had() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_IDLE};
    if port() == 0 {
        println!("SKIPPED the_bridge_lifts_a_thread_and_gives_back_what_it_had: no Metal bridge");
        return;
    }
    let (tell, told) = std::sync::mpsc::channel();
    let (order, orders) = std::sync::mpsc::channel::<i32>();
    let other = std::thread::spawn(move || {
        for priority in orders {
            // SAFETY: a plain call on the calling thread.
            unsafe { SetThreadPriority(GetCurrentThread(), priority) };
            tell.send(port()).unwrap();
        }
    });
    let set = |priority| {
        order.send(priority).unwrap();
        told.recv().unwrap()
    };
    let base = |port| crate::metal::thread_look(port).expect("the bridge answers for a living thread").base;
    let port = set(THREAD_PRIORITY_IDLE);
    let idle = base(port);
    assert!(idle < LIFTED, "{idle}");
    let had = Host.lift(port).expect("lifted");
    assert_eq!(base(port), LIFTED);
    assert_eq!((Host.give_back(port, had), base(port)), (Some(true), idle));
    // Given back once: a second time it has not what the lift gave.
    assert_eq!((Host.give_back(port, had), base(port)), (Some(false), idle));
    let had = Host.lift(port).expect("lifted");
    set(THREAD_PRIORITY_ABOVE_NORMAL);
    let set_since = base(port);
    assert_ne!(set_since, LIFTED);
    assert_eq!((Host.give_back(port, had), base(port)), (Some(false), set_since));
    let had = Host.lift(port).expect("lifted");
    drop(order);
    other.join().unwrap();
    let began = Instant::now();
    while Host.give_back(port, had).is_some() {
        assert!(began.elapsed() < Duration::from_secs(20), "a thread that is gone is still answered for");
        std::thread::sleep(MS);
    }
    assert_eq!(Host.lift(port), None);
}

#[test]
fn only_count_counts_and_only_one_lifts() {
    for (value, mode) in [
        (None, Mode::Off),
        (Some("0"), Mode::Off),
        (Some(""), Mode::Off),
        (Some("yes"), Mode::Off),
        (Some(" count "), Mode::Count),
        (Some("1"), Mode::Lift),
    ] {
        assert_eq!(mode_of(value), mode, "{value:?}");
    }
}

#[test]
fn a_place_knows_its_hold_from_the_take_to_the_end() {
    let place = Place::NEW;
    assert_eq!((place.held(), place.free()), (None, None));
    // An end whose take was not noted.
    place.end();
    assert_eq!((place.held(), place.free()), (None, None));
    place.begin(77, 5, Who::Fault);
    let first = place.held().unwrap();
    assert_eq!((first.port, first.thread, first.who, place.free()), (77, 5, Who::Fault as u8, None));
    place.end();
    assert_eq!((place.held(), place.free().is_some()), (None, true));
    place.begin(78, 6, Who::Take);
    let second = place.held().unwrap();
    assert_ne!(first.number, second.number);
    assert_eq!((second.port, second.thread, second.who), (78, 6, Who::Take as u8));
    // Taken without a port: nothing macOS could be asked about.
    place.end();
    place.begin(0, 6, Who::Take);
    assert_eq!((place.held(), place.free()), (None, None));
}

/// The case the switch is for: a holder that is ready and gets no core.
#[test]
fn a_long_hold_is_said_once_with_what_the_holder_did() {
    let mut s = Stand::new();
    s.place[0].begin(77, 548, Who::Writing);
    // Nobody waits: not looked at.
    s.look(None);
    s.wait(1);
    s.look(Some(look(100, true)));
    for _ in 0..13 {
        s.look(Some(look(110, true)));
    }
    s.look(Some(look(1110, true)));
    s.look(Some(look(1110, false)));
    assert!(s.said.is_empty(), "{:?}", s.said);
    s.place[0].end();
    s.wait(0);
    s.look(None);
    assert_eq!(s.said.len(), 1, "{:?}", s.said);
    let line = &s.said[0];
    for part in [
        "part 0 was seen held for 30 ms",
        "by thread 548 (writes said before)",
        "at priority 0, scheduled at 1",
        "it ran for 1.01 ms",
        "it had run at 1, its time stood still though it was ready at 13, it waited for something at 1",
    ] {
        assert!(line.contains(part), "{part}: {line}");
    }
    let sums = s.watch.sums.text((0, Duration::ZERO));
    assert!(sums.contains("1 holds") && sums.contains("1 of them for 20 ms") && sums.contains("the longest for 30 ms"), "{sums}");
    s.look(None);
    assert_eq!(s.said.len(), 1);
}

/// Many short holds one after the other are not one long one, and the last one's end is not lost where another begins.
#[test]
fn holds_one_after_the_other_are_told_apart() {
    let mut s = Stand::new();
    s.wait(2);
    for _ in 0..40 {
        s.place[0].begin(77, 1, Who::Take);
        s.look(Some(look(0, true)));
        s.place[0].end();
    }
    assert!(s.said.is_empty() && s.watch.sums.holds == 0, "{:?}", s.said);
    for _ in 0..3 {
        s.place[0].begin(77, 1, Who::Take);
        s.look(Some(look(0, true)));
        s.look(Some(look(0, true)));
        s.place[0].end();
    }
    s.look(None);
    assert_eq!((s.watch.sums.holds, s.watch.sums.said, s.watch.sums.longest), (3, 0, TICK));
}

/// Nobody holds the part and somebody still waits: no holder is blamed for it.
#[test]
fn a_part_free_though_waited_for_is_said() {
    let mut s = Stand::new();
    s.place[0].begin(77, 1, Who::Take);
    s.place[0].end();
    s.wait(1);
    for _ in 0..13 {
        s.look(None);
    }
    assert!(s.said.is_empty());
    s.wait(0);
    s.look(None);
    assert_eq!(s.said.len(), 1);
    assert!(s.said[0].contains("no holder's word on part 0 for 24 ms"), "{}", s.said[0]);
    assert_eq!((s.watch.sums.free, s.watch.sums.holds), (1, 0));
    // Taken and let go between two looks: begun again from there.
    s.wait(1);
    for _ in 0..20 {
        s.look(None);
        s.place[0].begin(77, 1, Who::Take);
        s.place[0].end();
    }
    assert_eq!(s.said.len(), 1);
}

#[test]
fn a_refused_look_is_counted_and_ends_nothing() {
    let mut s = Stand::new();
    s.place[0].begin(77, 1, Who::Take);
    s.wait(1);
    s.look(None);
    s.look(Some(look(0, true)));
    s.look(None);
    s.look(Some(look(0, false)));
    s.place[0].end();
    s.wait(0);
    s.look(None);
    assert_eq!((s.watch.sums.refused, s.watch.sums.holds, s.watch.sums.longest), (2, 1, 2 * TICK));
}

/// What tells a wait nobody is to blame for from none, and a watch that slept from one that saw nothing.
#[test]
fn the_sums_say_the_long_waits_and_how_far_apart_the_looks_were() {
    let waits = Waits::NEW;
    for ms in [19, 20, 208, 119] {
        waits.add(ms * MS);
    }
    let mut s = Stand::new();
    s.look(None);
    assert_eq!(s.watch.sums.apart, Duration::ZERO);
    s.look(None);
    s.now += 40 * MS;
    s.look(None);
    s.look(None);
    let sums = s.watch.sums.text(waits.take());
    assert!(sums.contains("waits that took 20 ms or longer: 3, the longest 208 ms; the longest from one look to the next: 42 ms"), "{sums}");
    assert_eq!(waits.take(), (0, Duration::ZERO));
    // The next line's time begins at the last look, not anew.
    s.watch.sums = Sums::NEW;
    s.now += 28 * MS;
    s.look(None);
    assert_eq!(s.watch.sums.apart, 30 * MS);
}

/// The lock itself: a hold is noted while it is, and over when the guards are let go.
#[test]
fn the_guards_leave_word_of_their_holder() {
    // (Before any take asks for one: the bridge is made here where no test has yet, not with the lock in hand.)
    port();
    // (From here on every test's takes leave word: nothing but the looking thread reads it.)
    LOOKED_AT.store(true, SeqCst);
    let part = 0;
    let _as = crate::delivery_log::taking_as(Who::Link);
    let held = super::super::guards(super::super::Over::parts(1));
    let place = &PLACES[part];
    let number = place.hold.load(SeqCst);
    // SAFETY: a plain call.
    let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    assert_eq!((number & 1, place.thread.load(SeqCst), place.who.load(SeqCst)), (1, me, Who::Link as u8));
    // One that waits is counted for as long as it does.
    let waiter = std::thread::spawn(|| drop(super::super::guards(super::super::Over::parts(1))));
    let began = Instant::now();
    while !place.waited_for() {
        assert!(began.elapsed() < Duration::from_secs(20), "nobody waits");
        std::thread::sleep(MS);
    }
    assert_eq!(place.hold.load(SeqCst), number);
    drop(held);
    assert_ne!(place.hold.load(SeqCst), number);
    waiter.join().unwrap();
}

/// The bridge's answers: a thread at work is ready and its time grows, one that sleeps is not.
#[test]
fn the_bridge_says_whether_a_thread_runs() {
    let own = port();
    if own == 0 {
        println!("SKIPPED the_bridge_says_whether_a_thread_runs: no Metal bridge");
        return;
    }
    let (tell, told) = std::sync::mpsc::channel();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let other = stop.clone();
    let works = std::thread::spawn(move || {
        tell.send(port()).unwrap();
        while !other.load(Relaxed) {
            std::hint::spin_loop();
        }
    });
    let (tell, asleep) = std::sync::mpsc::channel();
    let (wake, woken) = std::sync::mpsc::channel::<()>();
    let sleeps = std::thread::spawn(move || {
        tell.send(port()).unwrap();
        let _ = woken.recv();
    });
    let (busy, idle) = (told.recv().unwrap(), asleep.recv().unwrap());
    let ask = |port| crate::metal::thread_look(port).expect("the bridge answers for a living thread");
    let until = |what: &str, is: &dyn Fn() -> bool| {
        let began = Instant::now();
        while !is() {
            assert!(began.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(MS);
        }
    };
    let before = ask(busy);
    until("a busy thread's time grows by 5 ms", &|| ask(busy).ran >= before.ran + 5_000_000);
    until("a sleeping thread waits", &|| !ask(idle).ready);
    let slept = ask(idle);
    std::thread::sleep(20 * MS);
    assert_eq!(ask(idle).ran, slept.ran);
    assert!(ask(busy).ready);
    stop.store(true, Relaxed);
    drop(wake);
    works.join().unwrap();
    sleeps.join().unwrap();
    // Gone: refused, and not another thread's answer.
    until("a thread that is gone is refused", &|| crate::metal::thread_look(busy).is_none());
}
