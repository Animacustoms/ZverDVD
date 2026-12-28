//! The key to pick up, checked without the title: objects of the test's laid
//! out as the title's are.
//!
//! The keys' tests and those of the prompts on screen are from larp-macos
//! (`crates/larp-hle/src/carryprobe.rs`, GPL-3.0-or-later).

use super::*;
use crate::full::testtitle::{Title, allocations, test_lock};

const R: u32 = 0x52;
const E: u32 = 0x45;
const G: u32 = 0x47;

/// The action the test's prompts listen to, and another.
const LOOT: u32 = 0xa11c_e0ba;
const OTHER: u32 = 0xa11c_e0bc;
const LOOT_ID: u16 = 3;
const OTHER_ID: u16 = 4;
const CARRY_ID: u16 = 5;
/// The numbers of options: about carrying, and not.
const BODY: u32 = 0x1111;
const DOOR: u32 = 0x2222;
const USER: u8 = 1;

/// The title's callers get what its three functions answer.
#[test]
fn the_callers_get_the_titles_answers() {
    const ANSWER: u64 = 0xA5A5_0004_0000_0000;
    unsafe extern "system" fn two(at: usize, flag: u8) -> u64 {
        ANSWER + 10 * at as u64 + u64::from(flag)
    }
    unsafe extern "system" fn five(a: usize, b: usize, option: usize, d: usize, flag: u8) -> u64 {
        ANSWER + (10_000 * a + 1000 * b + 100 * option + 10 * d) as u64 + u64::from(flag)
    }
    let _lock = test_lock();
    let was = [
        (&ORIGINAL_PART_UPDATE, two as *const () as usize),
        (&ORIGINAL_WORLD_HOLD, two as *const () as usize),
        (&ORIGINAL_TARGET, five as *const () as usize),
    ]
    .map(|(original, title)| (original, original.swap(title, Ordering::AcqRel)));
    // SAFETY: the originals are the two above, which take any numbers.
    let answers = unsafe { [part_update_hook(4, 5), world_hold_hook(4, 5), target_hook(1, 2, 3, 4, 5)] };
    for (original, was) in was {
        original.store(was, Ordering::Release);
    }
    assert_eq!(answers, [ANSWER + 45, ANSWER + 45, ANSWER + 12_345]);
}

fn keys(of: [Option<u32>; 2]) -> CarryKeys {
    let keys = CarryKeys::new();
    keys.set(of);
    keys
}

fn down(keys: &CarryKeys) -> [bool; 2] {
    [
        keys.now.load(Ordering::Relaxed),
        keys.before.load(Ordering::Relaxed),
    ]
}

unsafe extern "system" fn carries(number: u32) -> u8 {
    u8::from(number == BODY)
}

/// The title's globals this part reads, with nothing kept from another test.
struct Game {
    base: usize,
    records: Vec<u64>,
    _on: crate::full::OnHere,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Game {
    fn new() -> Self {
        let lock = test_lock();
        let title = Title::new();
        let mut records = vec![0u64; 8 * RECORD_SIZE / 8];
        for (id, hash) in [(LOOT_ID, LOOT), (OTHER_ID, OTHER), (CARRY_ID, CARRY_ACTION)] {
            records[(usize::from(id) * RECORD_SIZE + RECORD_HASH) / 8] = u64::from(hash);
        }
        title.put(ACTION_RECORDS, records.as_ptr() as usize);
        title.put(ACTION_RECORDS_COUNT, 8u32);
        title.put(CURRENT_USER, USER);
        title.put_function(CARRIES, carries as *const () as usize);
        forget();
        BASE.store(title.base, Ordering::Release);
        KEYS.set([Some(R), None]);
        Self {
            base: title.base,
            records,
            _on: crate::full::on_in_this_test(),
            _lock: lock,
        }
    }

    /// Where the title keeps the state of the action `id`.
    fn values(&self, id: u16) -> usize {
        ActionRecords::now(self.base).unwrap().at + usize::from(id) * RECORD_SIZE + RECORD_VALUES
    }
}

fn forget() {
    BASE.store(0, Ordering::Release);
    SHARED.store(0, Ordering::Release);
    STAND_IN.store(0, Ordering::Release);
    KEYS.set([None; 2]);
    KEYS_FROM.store(0, Ordering::Release);
    WORLDS.lock().clear();
    ON_SCREEN.store(false, Ordering::Release);
}

impl Drop for Game {
    fn drop(&mut self) {
        forget();
    }
}

/// A prompt of the world, and the option it is of.
struct Offer {
    option: Box<[u64; 0x60]>,
    world: Box<[u64; 0x190]>,
}

impl Offer {
    /// One to pick up.
    fn new(game: &Game, text: &str) -> Self {
        let mut offer = Self {
            option: Box::new([0; 0x60]),
            world: Box::new([0; 0x190]),
        };
        offer.set(0, game.base + PICK_UP_CLASSES[0]);
        offer.set(OPTION_NUMBER, BODY);
        offer.set(OPTION_WORLD, offer.world());
        offer.listen(LOOT_ID, USER);
        offer.say(text, 1);
        offer
    }

    fn option(&self) -> usize {
        self.option.as_ptr() as usize
    }

    fn world(&self) -> usize {
        self.world.as_ptr() as usize
    }

    fn set<T: Copy>(&mut self, at: usize, value: T) {
        assert!(at + size_of::<T>() <= size_of_val(&*self.option));
        // SAFETY: inside the option.
        unsafe {
            (self.option.as_mut_ptr() as usize as *mut u8)
                .add(at)
                .cast::<T>()
                .write_unaligned(value)
        }
    }

    fn set_world<T: Copy>(&mut self, at: usize, value: T) {
        assert!(at + size_of::<T>() <= size_of_val(&*self.world));
        // SAFETY: inside the prompt.
        unsafe {
            (self.world.as_mut_ptr() as usize as *mut u8)
                .add(at)
                .cast::<T>()
                .write_unaligned(value)
        }
    }

    fn listen(&mut self, id: u16, user: u8) {
        let [a, b] = id.to_le_bytes();
        self.set(OPTION_ACTION, [a, b, user]);
    }

    /// Another text, with a number of its own.
    fn say(&mut self, text: &str, number: u32) {
        let mut string = [0u8; 16];
        string[..text.len()].copy_from_slice(text.as_bytes());
        string[15] = 0x80;
        self.set_world(WORLD_TEXT, string);
        self.set_world(WORLD_TEXT_NUMBER, number);
    }

    /// The title tests the option, as it does each frame.
    fn tested(&self) {
        about(self.option(), || ());
    }

    fn picks_up(&self) -> bool {
        WORLDS.picks_up(self.world())
    }
}

// What a prompt is for.

#[test]
fn an_option_to_pick_up_goes_by_its_class_its_number_and_its_action() {
    let game = Game::new();
    let mut offer = Offer::new(&game, "Lift");
    let is = |offer: &Offer| pick_up(game.base, offer.option()) == Some(BODY);
    assert!(is(&offer));
    offer.set(0, game.base + PICK_UP_CLASSES[1]);
    assert!(is(&offer));
    // The class of the body out of the trunk; no class at all; none to read.
    for class in [game.base + 0x064d_d8b0, 0, 8] {
        offer.set(0, class);
        assert!(!is(&offer), "{class:#x}");
    }
    offer.set(0, game.base + PICK_UP_CLASSES[0]);
    offer.set(OPTION_NUMBER, DOOR);
    assert_eq!(
        pick_up(game.base, offer.option()),
        None,
        "not about carrying"
    );
    offer.set(OPTION_NUMBER, BODY);
    for (id, user) in [(LOOT_ID, 0), (LOOT_ID, 2), (0, USER), (8, USER), (7, USER)] {
        offer.listen(id, user);
        assert!(!is(&offer), "{id} of {user}");
    }
    offer.listen(OTHER_ID, USER);
    assert!(!is(&offer), "the first one listened to another action");
    offer.listen(LOOT_ID, USER);
    assert!(is(&offer));
}

#[test]
fn the_first_thing_to_carry_says_which_action_that_is() {
    let game = Game::new();
    let mut offer = Offer::new(&game, "Lift");
    offer.set(OPTION_NUMBER, DOOR);
    offer.tested();
    assert_eq!(SHARED.load(Ordering::Relaxed), 0, "nothing to carry yet");
    offer.set(OPTION_NUMBER, BODY);
    offer.listen(CARRY_ID, USER);
    offer.tested();
    assert_eq!(SHARED.load(Ordering::Relaxed), 0, "it has the key already");
    KEYS_FROM.store(9, Ordering::Relaxed);
    offer.listen(OTHER_ID, USER);
    offer.tested();
    assert_eq!(SHARED.load(Ordering::Relaxed), OTHER);
    assert_eq!(
        KEYS_FROM.load(Ordering::Relaxed),
        0,
        "the keys are read again"
    );
}

/// The title uses its objects again for others: what was noted of a prompt
/// holds only while everything it was noted by is as it was.
#[test]
fn a_prompt_that_became_another_is_none_to_pick_up() {
    let game = Game::new();
    let mut offer = Offer::new(&game, "Lift");
    offer.tested();
    assert!(offer.picks_up());

    offer.set(0, game.base + 0x064d_d8b0);
    assert!(!offer.picks_up(), "another class");
    offer.set(0, game.base + PICK_UP_CLASSES[0]);
    offer.set(OPTION_NUMBER, DOOR);
    assert!(!offer.picks_up(), "another number");
    offer.set(OPTION_NUMBER, BODY);
    offer.set(OPTION_WORLD, 0usize);
    assert!(!offer.picks_up(), "the option has another prompt");
    offer.set(OPTION_WORLD, offer.world());
    offer.say("Search", 2);
    assert!(!offer.picks_up(), "another text");
    offer.tested();
    assert!(offer.picks_up(), "until the option was looked at with it");
}

#[test]
fn a_text_the_title_gives_the_prompt_in_the_call_counts_at_once() {
    let game = Game::new();
    let mut offer = Offer::new(&game, "Lift");
    let option = offer.option();
    let given = about(option, || {
        offer.say("Take", 7);
        WORLDS.picks_up(offer.world())
    });
    assert!(!given, "noted with its first text");
    assert!(offer.picks_up());
}

/// Every option comes by every frame.
#[test]
fn a_look_at_an_option_allocates_nothing() {
    let game = Game::new();
    let mut offer = Offer::new(&game, "Lift");
    offer.tested();
    for number in [BODY, DOOR] {
        offer.set(OPTION_NUMBER, number);
        let look = || {
            (0..100).for_each(|_| {
                offer.tested();
                drop(world_scope(offer.world()));
                WORLDS.update();
            });
        };
        assert_eq!(allocations(look), 0, "{number:#x}");
    }
}

#[test]
fn the_prompts_kept_are_few() {
    let game = Game::new();
    let offers: Vec<Offer> = (0..100).map(|_| Offer::new(&game, "Lift")).collect();
    offers.iter().for_each(Offer::tested);
    assert_eq!(WORLDS.lock().len(), MOST_WORLDS);
    assert!(offers[99].picks_up());
}

// What is on screen.

#[test]
fn a_prompt_is_on_screen_while_the_title_stamps_it() {
    let game = Game::new();
    let mut offer = Offer::new(&game, "Lift");
    let mut step = |frame: Option<u32>| {
        if let Some(frame) = frame {
            offer.set_world(WORLD_STAMP, frame);
        }
        offer.tested();
        WORLDS.update()
    };
    assert!(!step(None), "an option alone is no prompt on screen");
    assert!(!step(None));
    assert!(step(Some(100)));
    assert!(step(Some(101)));
    assert!(step(None), "a frame the title left out");
    assert!(step(Some(103)));
    // Hidden: the title goes on testing the option.
    let after: Vec<bool> = (0..200).map(|_| step(None)).collect();
    assert_eq!(after[..3], [true, true, false]);
    assert!(
        after[2..].iter().all(|on| !on),
        "nor when it was forgotten and found again"
    );
    assert!(step(Some(400)) || step(Some(401)), "shown again");
}

#[test]
fn r_reloads_as_soon_as_the_prompt_turns_into_another() {
    let game = Game::new();
    let keys = keys([Some(R), None]);
    let mut offer = Offer::new(&game, "Lift");
    for frame in 100..103 {
        offer.set_world(WORLD_STAMP, frame);
        offer.tested();
        WORLDS.update();
    }
    assert!(WORLDS.update(), "on screen");
    offer.set(OPTION_NUMBER, DOOR);
    offer.set_world(WORLD_STAMP, 103u32);
    offer.tested();
    assert!(
        !keys.event(R, true, WORLDS.update()),
        "at the next update, with no time to wait out"
    );
}

// What the title reads and shows.

#[test]
fn only_a_prompt_to_pick_up_reads_the_key() {
    let game = Game::new();
    let offer = Offer::new(&game, "Lift");
    let (held, up) = (AtomicBool::new(true), AtomicBool::new(false));
    let [loot, other] = [LOOT_ID, OTHER_ID].map(|id| game.values(id));
    let read = |at, down| value(at, down, || true);
    offer.tested();
    assert_eq!(read(loot, &held), None, "outside of it the title's own");
    about(offer.option(), || {
        assert_eq!(read(loot, &held), Some(1.0));
        assert_eq!(read(loot, &up), Some(0.0));
        assert_eq!(read(other, &held), None, "another action");
        assert_eq!(read(loot + 8, &held), None, "not where a record's is");
        assert_eq!(value(loot, &held, || false), None, "a pad is in use");
    });
    // The parts of its prompt, by the one inside it.
    let part = part_scope(offer.world() + WORLD_PART_INSIDE);
    assert_eq!(read(loot, &held), Some(1.0));
    drop(part);
    let part = part_scope(offer.world() + WORLD_PART_INSIDE + 8);
    assert_eq!(read(loot, &held), None);
    drop(part);
    assert_eq!(PICKING_UP.with(Cell::get), 0);
}

#[test]
fn with_the_mode_off_the_title_is_left_alone() {
    let game = Game::new();
    let offer = Offer::new(&game, "Lift");
    offer.tested();
    let loot = game.values(LOOT_ID);
    let built = Built {
        action: LOOT,
        text: "Lift".into(),
        widget: 0,
        world: offer.world(),
        actions: Vec::new(),
    };
    let held = AtomicBool::new(true);
    let scope = world_scope(offer.world());
    assert_eq!(value(loot, &held, || true), Some(1.0));
    assert!(shown_instead(&built).is_some());
    // No key of its own is the same as no mode.
    KEYS.set([None; 2]);
    assert_eq!(value(loot, &held, || true), None);
    assert_eq!(shown_instead(&built), None);
    KEYS.set([Some(R), None]);
    std::thread::scope(|threads| {
        // The mode is on for the test's own thread alone.
        threads.spawn(|| {
            let _scope = world_scope(built.world);
            assert_eq!(PICKING_UP.with(Cell::get), 0);
            about(offer.option(), || {
                assert_eq!(value(loot, &held, || true), None);
            });
            assert_eq!(shown_instead(&built), None);
            assert!(!takes_key(R, true));
        });
    });
    drop(scope);
}

/// The prompt shows a number of its own, which is the title's action again for
/// the pad's button and the picking up's for the keys.
#[test]
fn the_prompts_icon_is_the_pads_button_or_the_key_to_pick_up() {
    let game = Game::new();
    let offer = Offer::new(&game, "Lift");
    offer.tested();
    let built = |world, text: &str| Built {
        action: LOOT,
        text: text.into(),
        widget: 0,
        world,
        actions: Vec::new(),
    };
    let ours = Some(LOOT ^ 1);
    assert_eq!(shown_instead(&built(offer.world(), "")), ours);
    assert_eq!(shown_instead(&built(0x1_2345, "")), None, "another prompt");
    assert_eq!(shown_instead(&built(0, " Lift ")), ours, "built again");
    assert_eq!(shown_instead(&built(0, "Search")), None);
    assert_eq!(shown_instead(&built(0, "")), None);

    let text = |action: u32| format!("INPUTHC_0x{action:08X}").into_bytes();
    let title = text_for_the_title(&text(LOOT ^ 1)).expect("ours");
    assert_eq!(title.text(), text(LOOT));
    assert_eq!(title.0[NAME], 0, "the title reads up to a NUL");
    let keys = text_for_the_keys(&text(LOOT ^ 1)).expect("ours");
    assert_eq!(keys.text(), text(CARRY_ACTION));
    let lower = format!("INPUTHC_{:08x}", LOOT ^ 1).into_bytes();
    assert_eq!(text_for_the_title(&lower), Some(title));
    let longer = [text(LOOT ^ 1), b"_extra".to_vec()].concat();
    for none in [&text(LOOT)[..], &text(OTHER), &longer, b"INPUT_JUMP", b""] {
        assert_eq!(text_for_the_title(none), None);
        assert_eq!(text_for_the_keys(none), None);
    }
    STAND_IN.store(0, Ordering::Relaxed);
    assert_eq!(text_for_the_title(&text(0)), None, "nothing to carry yet");
    assert_eq!(shown_instead(&built(offer.world(), "")), None);
}

/// The number in the prompt's text must be nobody's: an action of the title's
/// with it would show and read as picking up.
#[test]
fn the_number_of_the_prompt_is_no_action_of_the_titles() {
    let mut game = Game::new();
    let record = 6 * RECORD_SIZE + RECORD_HASH;
    game.records[record / 8] = u64::from(LOOT ^ 1);
    let offer = Offer::new(&game, "Lift");
    offer.tested();
    assert_eq!(STAND_IN.load(Ordering::Relaxed), LOOT ^ 2);
    let taken = format!("INPUTHC_0x{:08X}", LOOT ^ 1).into_bytes();
    assert_eq!(text_for_the_title(&taken), None, "the title's own");
    assert_eq!(free_number(0x10, LOOT), 0, "no records to look through");
}

/// The update of the mapper brings the parts together: whom the key is shared
/// with, what is on screen, and whose a press is.
#[test]
fn an_update_reads_the_keys_again_and_sees_the_prompt() {
    let game = Game::new();
    let mut offer = Offer::new(&game, "Lift");
    // (As if read already: the table of the tests may have no such key.)
    for frame in 100..103 {
        offer.set_world(WORLD_STAMP, frame);
        offer.tested();
        KEYS_FROM.store(keymap::generation(), Ordering::Release);
        tick();
    }
    assert!(KEYS.any(), "the same table: the keys stay");
    assert!(ON_SCREEN.load(Ordering::Relaxed));
    assert!(takes_key(R, true), "the prompt's");
    tick();
    assert!(down(&KEYS)[0]);
    assert!(takes_key(R, false));
    (0..STILL_GONE + 1).for_each(|_| tick());
    assert!(!takes_key(R, true), "off the screen it is reload's");
    assert!(!takes_key(R, false));

    KEYS_FROM.store(keymap::generation() + 1, Ordering::Release);
    KEYS.set([Some(G), Some(E)]);
    tick();
    let table = keys_of(&keymap::in_mapper().bindings, LOOT);
    let now = [0, 1].map(|n| KEYS.keys[n].load(Ordering::Relaxed));
    assert_eq!(now, table.map(|key| key.unwrap_or(NO_KEY)), "read again");
}

// The keys.

#[test]
fn r_reloads_unless_a_prompt_to_pick_up_is_on_screen() {
    let keys = keys([Some(R), None]);
    for _ in 0..2 {
        assert!(!keys.event(R, true, false), "reload gets the press");
        assert!(!keys.event(R, false, false), "and the release");
        assert!(keys.event(R, true, true), "the prompt's");
        assert!(keys.event(R, false, true));
    }
    for pressed in [true, false] {
        assert!(!keys.event(E, pressed, true), "loot stays on its key");
    }
}

#[test]
fn a_release_goes_where_its_press_went() {
    let keys = keys([Some(R), None]);
    assert!(keys.event(R, true, true));
    assert!(
        keys.event(R, true, false),
        "sent again after the prompt went: no reload"
    );
    assert!(keys.event(R, false, false));
    assert!(!keys.event(R, true, false), "the next press reloads");
    assert!(
        !keys.event(R, false, true),
        "its release is not lost to a prompt that came up"
    );
}

#[test]
fn a_key_held_since_before_the_prompt_is_not_the_prompts() {
    let keys = keys([Some(R), None]);
    let read = || {
        keys.update(true);
        down(&keys)[0]
    };
    assert!(!keys.event(R, true, false), "reload gets the press");
    // The prompt comes up with R still down, for as long as it likes.
    for _ in 0..4 {
        assert!(!read(), "one press, one action");
    }
    assert!(!keys.event(R, false, true), "reload gets the release");
    assert!(!read());
    assert!(keys.event(R, true, true), "pressed anew it picks up");
    assert!(read());
    assert!(keys.event(R, false, true));
    assert!(!read());
}

#[test]
fn the_prompt_reads_the_key_an_update_at_a_time() {
    let keys = keys([Some(R), Some(G)]);
    let step = |event: Option<(u32, bool)>| {
        if let Some((key, pressed)) = event {
            keys.event(key, pressed, true);
        }
        keys.update(true);
        down(&keys)
    };
    assert_eq!(step(Some((R, true))), [true, false]);
    assert_eq!(step(None), [true, true]);
    step(Some((G, true)));
    assert_eq!(
        step(Some((R, false))),
        [true, true],
        "the second key holds on"
    );
    assert_eq!(step(Some((G, false))), [false, true]);
    assert_eq!(step(None), [false, false]);
}

/// At 25 frames a second a quick tap fits between two updates.
#[test]
fn a_tap_between_two_updates_is_a_press() {
    let keys = keys([Some(R), None]);
    let tap = || {
        assert!(keys.event(R, true, true));
        assert!(keys.event(R, false, true));
    };
    let step = |on_screen| {
        keys.update(on_screen);
        down(&keys)
    };
    tap();
    assert_eq!(step(true), [true, false]);
    assert_eq!(step(true), [false, true], "once");
    assert_eq!(step(true), [false, false]);
    tap();
    assert_eq!(step(false), [false, false], "the prompt is gone");
    assert_eq!(step(true), [false, false], "nor for the next one");
    // Held, it is one press however often it is sent.
    assert!(keys.event(R, true, true));
    assert_eq!(step(true), [true, false]);
    assert!(keys.event(R, true, true));
    assert!(keys.event(R, false, true));
    assert_eq!(step(true), [false, true]);
}

#[test]
fn a_key_held_for_a_prompt_that_is_gone_is_not_the_next_ones() {
    let keys = keys([Some(R), Some(G)]);
    let step = |on_screen| {
        keys.update(on_screen);
        down(&keys)
    };
    assert!(keys.event(R, true, true));
    assert_eq!(step(true), [true, false]);
    assert_eq!(step(false), [false, true], "the first prompt is gone");
    assert_eq!(step(false), [false, false]);
    for _ in 0..3 {
        assert!(
            keys.event(R, true, true),
            "a repeat of the held key is not reload's"
        );
        assert_eq!(
            step(true),
            [false, false],
            "nor a press for the next prompt"
        );
    }
    assert!(keys.event(G, true, true));
    assert_eq!(step(true), [true, false], "the other key is a new press");
    assert!(keys.event(G, false, true));
    assert_eq!(step(true), [false, true]);
    assert!(
        keys.event(R, false, true),
        "reload does not get the release"
    );
    assert_eq!(step(true), [false, false]);
    assert!(keys.event(R, true, true));
    assert_eq!(step(true), [true, false], "pressed anew it picks up");
}

#[test]
fn a_lost_focus_and_other_keys_let_go() {
    let keys = keys([Some(R), None]);
    for let_go in [
        |k: &CarryKeys| k.release(),
        |k: &CarryKeys| k.set([Some(G), None]),
    ] {
        keys.set([Some(R), None]);
        assert!(keys.event(R, true, true));
        keys.update(true);
        let_go(&keys);
        assert!(!down(&keys)[0]);
        assert!(!keys.event(R, false, true));
    }
    assert!(
        !keys.event(R, true, true),
        "R is reload's alone once G picks up"
    );
    assert!(keys.event(G, true, true));
    keys.set([None; 2]);
    assert!(!keys.any());
    assert!(!keys.event(NO_KEY, true, true));
}

#[test]
fn picking_up_follows_the_players_key() {
    crate::full::sample::needs_sample!();
    let loot = joaat("INPUT_LOOT3");
    let mut table: Vec<keymap::Binding> = keymap::list()
        .iter()
        .cloned()
        .map(|b| keymap::Binding {
            keys: b.defaults,
            ..b
        })
        .collect();
    assert_eq!(
        keys_of(&table, 0),
        [Some(R), None],
        "whom it is shared with"
    );
    assert_eq!(keys_of(&table, loot), [Some(R), None]);
    let mut bind = |action, keys| {
        for b in table.iter_mut().filter(|b| b.action_hash == action) {
            b.keys = keys;
        }
        keys_of(&table, loot)
    };
    bind(loot, [Some(E), None]);
    assert_eq!(bind(CARRY_ACTION, [Some(G), Some(R)]), [Some(G), Some(R)]);
    assert_eq!(bind(CARRY_ACTION, [None; 2]), [None; 2]);
    assert_eq!(
        bind(CARRY_ACTION, [Some(R), Some(E)]),
        [None; 2],
        "E picks up as the title has it"
    );
}
