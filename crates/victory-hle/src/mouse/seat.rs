//! Whether the player sits in a vehicle, and at its controls: read from the
//! title's entities as larp reads them (`crates/larp-hle/src/vehicle.rs`,
//! GPL-3.0-or-later, there from Darner by TrustNo1), through
//! [`super::memory`]. Nothing is hooked or written.

use super::memory::{follow, pointer, read};
use super::screens::PLAYER;

/// An entity's kind (+0x30) and handle (+0x9c): 17 bits of place in its pool,
/// then the kind again.
const VEHICLE: u8 = 2;
const PERSON: u8 = 3;
const PLACE: u32 = 0x0001_ffff;
const KIND: u32 = 0x003e_0000;

/// The people's components: how many kinds, the map from a person to a slot
/// of each, the pools.
const PERSON_COMPONENTS: (usize, usize, usize) = (0x0abb_eecc, 0x0abb_eed8, 0x0abb_eee8);
/// The components that say which vehicle someone is in.
const IN_VEHICLE: u64 = 0x47;
const IN_VEHICLE_TOO: u64 = 0x46;
/// The pool of people, and where else it is found.
const PEOPLE: [usize; 2] = [0x0abb_6918, 0x0abb_e7d8];
/// The registry of components by kind of entity; the slot of a vehicle's
/// seats in it.
const REGISTRY: usize = 0x0abb_f3b0;
const REGISTRY_ENTRY: usize = 0x238;
const SEATS: usize = 0x77;

/// Where the player sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Seat {
    /// On foot, or not known.
    #[default]
    None,
    /// At the wheel of a car, a bike, a boat: W and S are the pedals.
    Driver,
    /// At the controls of an aircraft.
    Pilot,
    Passenger,
}

/// # Safety
/// `base` is the image of build 1.0.2.1 (or a test's stand-in).
pub(crate) unsafe fn read_seat(base: usize) -> Seat {
    // SAFETY: the caller's promise.
    unsafe {
        let Some((player, vehicle)) = players_vehicle(base) else {
            return Seat::None;
        };
        if driver(base, vehicle) != Some(player) {
            return Seat::Passenger;
        }
        match vehicle_type(vehicle) {
            Some(1 | 5 | 6) => Seat::Pilot, // planes, helicopters, airships
            _ => Seat::Driver,
        }
    }
}

/// Component `which` of the player.
///
/// # Safety
/// As [`read_seat`].
pub(crate) unsafe fn players_component(base: usize, which: u64) -> Option<u64> {
    // SAFETY: the caller's promise.
    unsafe {
        let player = follow((base + PLAYER) as u64)?;
        if read::<u8>(player + 0x30)? != PERSON {
            return None;
        }
        person_component(base, read::<u32>(player + 0x9c)?, which)
    }
}

unsafe fn players_vehicle(base: usize) -> Option<(u64, u64)> {
    // SAFETY: the caller's promise.
    unsafe {
        let player = follow((base + PLAYER) as u64)?;
        if read::<u8>(player + 0x30)? != PERSON {
            return None;
        }
        let handle = read::<u32>(player + 0x9c)?;
        let is_vehicle = |v: &u64| read::<u8>(v + 0x30) == Some(VEHICLE);
        let first = || {
            let component = person_component(base, handle, IN_VEHICLE)?;
            let inside = read::<u32>(component + 0x10)? & 0x20 != 0;
            follow(component + 0x898).filter(|v| inside && is_vehicle(v))
        };
        let second = || {
            let component = person_component(base, handle, IN_VEHICLE_TOO)?;
            let inside = read::<u8>(component + 0xdb2)? & 1 != 0;
            follow(component + 0xda0).filter(|v| inside && is_vehicle(v))
        };
        Some((player, first().or_else(second)?))
    }
}

/// Component `which` of the entity at `place`, of `kinds` kinds.
unsafe fn component(place: u32, kinds: u64, map: u64, pools: u64, which: u64) -> Option<u64> {
    if place == PLACE || !(1..=512).contains(&kinds) || which >= kinds {
        return None;
    }
    // SAFETY: the caller's promise.
    unsafe {
        let slot = read::<u16>(map.checked_add((u64::from(place) * kinds + which) * 2)?)?;
        let pool = follow(pools.checked_add(which * 16)?)?;
        let size = read::<u64>(pools + which * 16 + 8)?;
        if slot == 0xffff || !(1..=0x4_0000).contains(&size) {
            return None;
        }
        Some(pool + u64::from(slot) * size).filter(|&at| pointer(at))
    }
}

unsafe fn person_component(base: usize, handle: u32, which: u64) -> Option<u64> {
    if handle & KIND != u32::from(PERSON) << 17 {
        return None;
    }
    let (kinds, map, pools) = PERSON_COMPONENTS;
    // SAFETY: the caller's promise.
    unsafe {
        let kinds = u64::from(read::<u32>((base + kinds) as u64)?);
        let (map, pools) = (
            read::<u64>((base + map) as u64)?,
            read::<u64>((base + pools) as u64)?,
        );
        component(handle & PLACE, kinds, map, pools, which)
    }
}

/// Who sits at the controls.
unsafe fn driver(base: usize, vehicle: u64) -> Option<u64> {
    // SAFETY: the caller's promise.
    unsafe {
        let handle = read::<u32>(vehicle + 0x9c)?;
        if handle & KIND != u32::from(VEHICLE) << 17 {
            return None;
        }
        let registry = base + REGISTRY + usize::from(VEHICLE) * REGISTRY_ENTRY;
        let at = |offset: usize| (registry + offset) as u64;
        let which = read::<u8>(at(SEATS))?;
        if which == 0xff {
            return None;
        }
        let kinds = u64::from(read::<u32>(at(0x14))?);
        let seats = component(
            handle & PLACE,
            kinds,
            read(at(0x20))?,
            read(at(0x30))?,
            u64::from(which),
        )? + 0x40;
        let seat = u64::from(read::<u8>(seats)?);
        if seat > 15 {
            return None;
        }
        person(base, read::<u32>(seats + 0x44 + seat * 4)?)
    }
}

/// The person a reference names, if that one is still there.
unsafe fn person(base: usize, reference: u32) -> Option<u64> {
    let place = u64::from(reference & PLACE);
    if place == u64::from(PLACE) {
        return None;
    }
    // SAFETY: the caller's promise.
    unsafe {
        let pool = PEOPLE
            .into_iter()
            .find_map(|rva| follow((base + rva) as u64))?;
        let size = u64::from(read::<u32>(pool + 8)?);
        let used = read::<u32>(pool + 0x30)?;
        let flags = read::<u32>(follow(pool + 0x28)? + place * 4)?;
        let same = flags & used == used && flags & 0x07fe_0000 == reference & 0xfffe_0000;
        if used == 0 || !(1..=0x4_0000).contains(&size) || !same {
            return None;
        }
        let person = follow(pool)? + place * size;
        (read::<u8>(person + 0x30)? == PERSON).then_some(person)
    }
}

/// The vehicle's type, from its model: 0 a car, 1 a plane, 5 a helicopter,
/// 6 an airship, 7 and 8 bikes, 9 to 11 boats.
unsafe fn vehicle_type(vehicle: u64) -> Option<u32> {
    // SAFETY: the caller's promise.
    unsafe {
        let model = follow(vehicle + 0x20)?;
        if read::<u8>(model + 0x99)? & 7 != 5 {
            return None;
        }
        read::<u32>(model + 0x1dc)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_title::Title;
    use super::*;

    #[test]
    fn the_seat_is_read_from_the_entities() {
        let mut title = Title::new();
        // SAFETY: the test's stand-in for the image, here and below.
        let seat = |title: &Title| unsafe { read_seat(title.base) };
        assert_eq!(seat(&title), Seat::None, "nothing there");

        // Two people in the pool; the player is the second.
        let people = title.heap(0x200);
        let (other, player) = (people, people + 0x100);
        for (i, person) in [other, player].into_iter().enumerate() {
            title.write(person + 0x30, PERSON);
            title.write(person + 0x9c, 3u32 << 17 | i as u32);
        }
        let flags = title.heap(8);
        title.write(flags, 1u32 << 31);
        title.write(flags + 4, 1u32 << 31);
        let pool = title.heap(0x40);
        title.write(pool, people);
        title.write(pool + 8, 0x100u32);
        title.write(pool + 0x28, flags);
        title.write(pool + 0x30, 1u32 << 31);
        title.put(PEOPLE[0], pool);
        title.put(PLAYER, player);

        // The player's component says which vehicle.
        let kinds = 0x48u64;
        let map = title.heap(2 * 2 * kinds as usize);
        for i in 0..2 * kinds {
            title.write(map + i * 2, 0xffffu16);
        }
        title.write(map + (kinds + IN_VEHICLE) * 2, 0u16);
        let inside = title.heap(0x8a0);
        let pools = title.heap(16 * kinds as usize);
        title.write(pools + IN_VEHICLE * 16, inside);
        title.write(pools + IN_VEHICLE * 16 + 8, 0x8a0u64);
        title.put(PERSON_COMPONENTS.0, kinds as u32);
        title.put(PERSON_COMPONENTS.1, map);
        title.put(PERSON_COMPONENTS.2, pools);
        let (vehicle, model) = (title.heap(0x100), title.heap(0x200));
        title.write(vehicle + 0x20, model);
        title.write(vehicle + 0x30, VEHICLE);
        title.write(vehicle + 0x9c, 2u32 << 17);
        title.write(model + 0x99, 5u8);
        title.write(inside + 0x898, vehicle);
        assert_eq!(seat(&title), Seat::None, "beside it");
        title.write(inside + 0x10, 0x20u32);
        assert_eq!(seat(&title), Seat::Passenger, "nobody known at the wheel");

        // The vehicle's seats: the driver's is the third.
        let seats = title.heap(0x100);
        title.write(seats + 0x40, 2u8);
        let (seat_map, seat_pools) = (title.heap(8), title.heap(16));
        title.write(seat_pools, seats);
        title.write(seat_pools + 8, 0x100u64);
        let registry = REGISTRY + 2 * REGISTRY_ENTRY;
        title.put(registry + 0x14, 1u32);
        title.put(registry + 0x20, seat_map);
        title.put(registry + 0x30, seat_pools);
        title.put(registry + SEATS, 0u8);
        title.write(seats + 0x40 + 0x44 + 8, 0u32);
        assert_eq!(seat(&title), Seat::Passenger, "another drives");
        title.write(seats + 0x40 + 0x44 + 8, 1u32);
        assert_eq!(seat(&title), Seat::Driver);
        title.write(model + 0x1dc, 5u32);
        assert_eq!(seat(&title), Seat::Pilot);
        title.write(model + 0x1dc, 9u32);
        assert_eq!(seat(&title), Seat::Driver, "a boat");
    }
}
