//! Driver and seat layout for the 1.0.2.1 title build, from Darner's mousehook.
//! The input thread can race a despawn. Read integer fields through Windows so
//! an inaccessible or released allocation yields no driver controls for this poll.
use std::sync::atomic::{AtomicUsize, Ordering};
use windows_sys::Win32::System::{Diagnostics::Debug::ReadProcessMemory, Threading::GetCurrentProcess};

static IMAGE: AtomicUsize = AtomicUsize::new(0);
const INDEX_MASK: usize = 0x1ffff;
const PED_POOL: usize = 0x0abb_6918;
const ENTITY_POOL_PED: usize = 0x0abb_e7d8;
const PED_COMP_STRIDE: usize = 0x0abb_eecc;
const PED_COMP_MAP: usize = 0x0abb_eed8;
const PED_COMP_POOLS: usize = 0x0abb_eee8;
const VEHICLE_REGISTRY: usize = 0x0abb_f3b0 + 2 * 0x238;

pub(super) fn set_image(base: usize) {
    IMAGE.store(base, Ordering::Release);
}

fn read<const N: usize>(address: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    let mut count = 0;
    // SAFETY: Windows checks the source in our own process; bytes has N writable bytes.
    let ok = unsafe {
        ReadProcessMemory(GetCurrentProcess(), address as _, bytes.as_mut_ptr().cast(), N, &mut count)
    };
    (ok != 0 && count == N).then_some(bytes)
}

fn byte(at: usize) -> Option<u8> { Some(read::<1>(at)?[0]) }
fn word(at: usize) -> Option<u32> { Some(u32::from_le_bytes(read(at)?)) }
fn pointer(at: usize) -> Option<usize> {
    let ptr = usize::from_le_bytes(read(at)?);
    (0x10000..0x0000_8000_0000_0000).contains(&ptr).then_some(ptr)
}

fn entity_index(handle: u32, kind: u32) -> Option<usize> {
    let index = handle as usize & INDEX_MASK;
    ((handle >> 17) & 31 == kind && index != INDEX_MASK).then_some(index)
}

fn component(index: usize, stride: usize, map: usize, pools: usize, kind: usize) -> Option<usize> {
    if stride > 512 || kind >= stride { return None; }
    let slot = u16::from_le_bytes(read(map + 2 * (index * stride + kind))?);
    if slot == u16::MAX { return None; }
    let pool = pools + 16 * kind;
    let size = usize::from_le_bytes(read(pool + 8)?);
    if !(1..=0x40000).contains(&size) { return None; }
    Some(pointer(pool)? + usize::from(slot) * size)
}

fn current_vehicle(base: usize, ped: usize) -> Option<usize> {
    let index = entity_index(word(ped + 0x9c)?, 3)?;
    let stride = word(base + PED_COMP_STRIDE)? as usize;
    let map = pointer(base + PED_COMP_MAP)?;
    let pools = pointer(base + PED_COMP_POOLS)?;
    // The title retains its last vehicle pointer after an exit. Only accept
    // either component while its corresponding seated flag is still set.
    for (kind, flag_offset, flag, ptr_offset) in [(0x47, 0x10, 0x20, 0x898), (0x46, 0xdb2, 1, 0xda0)] {
        if let Some(comp) = component(index, stride, map, pools, kind)
            && byte(comp + flag_offset).is_some_and(|v| v & flag != 0)
            && let Some(vehicle) = pointer(comp + ptr_offset)
            && byte(vehicle + 0x30) == Some(2)
        {
            return Some(vehicle);
        }
    }
    None
}

fn occupant(base: usize, handle: u32) -> Option<usize> {
    let index = handle as usize & INDEX_MASK;
    if index == INDEX_MASK { return None; }
    let pool = pointer(base + PED_POOL).or_else(|| pointer(base + ENTITY_POOL_PED))?;
    let size = word(pool + 8)? as usize;
    if !(1..=0x40000).contains(&size) { return None; }
    let flags = word(pointer(pool + 0x28)? + index * 4)?;
    let occupied = word(pool + 0x30)?;
    if occupied == 0 || flags & occupied != occupied || flags & 0x07fe_0000 != handle & 0xfffe_0000 {
        return None;
    }
    Some(pointer(pool)? + index * size)
}

fn driver_for(base: usize, ped: usize) -> Option<bool> {
    if byte(ped + 0x30)? != 3 { return None; }
    let vehicle = current_vehicle(base, ped)?;
    let index = entity_index(word(vehicle + 0x9c)?, 2)?;
    let reg = base + VEHICLE_REGISTRY;
    let seat_slot = byte(reg + 0x77)?;
    if seat_slot == 0xff { return None; }
    let seats = component(index, word(reg + 0x14)? as usize, pointer(reg + 0x20)?,
        pointer(reg + 0x30)?, usize::from(seat_slot))? + 0x40;
    let driver_slot = byte(seats)? as usize;
    if driver_slot > 15 || occupant(base, word(seats + 0x44 + 4 * driver_slot)?)? != ped {
        return Some(false);
    }
    let model = pointer((vehicle & !0xf) + 0x20)?;
    if byte(model + 0x99)? & 7 != 5 { return None; }
    Some(!matches!(word(model + 0x1dc)?, 1 | 5 | 6))
}

pub(crate) fn at_wheel() -> bool {
    let base = IMAGE.load(Ordering::Acquire);
    if base == 0 { return false; }
    // These flags also work with native mouse aiming disabled.
    if [super::UI_FRONTEND_ACTIVE, super::USER_PAUSE, super::MENU_PAUSE, super::SYS_PAUSE]
        .iter().any(|offset| byte(base + offset) != Some(0))
    {
        return false;
    }
    pointer(base + super::LOCAL_PLAYER).and_then(|ped| driver_for(base, ped)).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put32(bytes: &mut [u8], offset: usize, n: u32) {
        bytes[offset..offset + 4].copy_from_slice(&n.to_le_bytes());
    }

    fn put_ptr(bytes: &mut [u8], offset: usize, ptr: usize) {
        bytes[offset..offset + 8].copy_from_slice(&ptr.to_le_bytes());
    }

    #[test]
    fn driving_requires_a_live_driver_seat_in_a_ground_vehicle() {
        // Only the range that contains the verified build's component globals.
        let mut globals = vec![0; VEHICLE_REGISTRY + 256 - PED_POOL];
        let base = globals.as_ptr() as usize - PED_POOL;
        let mut ped = [0; 256];
        let player = ped.as_ptr() as usize;
        let mut pool = [0; 64];
        let handle = 0x0046_0000;
        let flags = [0x8000_0000u32 | handle];
        ped[0x30] = 3;
        put32(&mut ped, 0x9c, handle);
        put_ptr(&mut pool, 0, player);
        put32(&mut pool, 8, 256);
        put_ptr(&mut pool, 0x28, flags.as_ptr() as usize);
        put32(&mut pool, 0x30, 0x8000_0000);
        put_ptr(&mut globals, 0, pool.as_ptr() as usize);

        let mut state = vec![0u8; 0x900];
        let mut map = [u16::MAX; 0x48];
        let mut pools = [0usize; 0x48 * 2];
        map[0x47] = 0;
        pools[0x47 * 2] = state.as_ptr() as usize;
        pools[0x47 * 2 + 1] = state.len();
        put32(&mut globals, PED_COMP_STRIDE - PED_POOL, map.len() as u32);
        put_ptr(&mut globals, PED_COMP_MAP - PED_POOL, map.as_ptr() as usize);
        put_ptr(&mut globals, PED_COMP_POOLS - PED_POOL, pools.as_ptr() as usize);

        #[repr(align(16))]
        struct Vehicle([u8; 256]);
        let mut vehicle = Vehicle([0; 256]);
        let mut model = [0u8; 512];
        model[0x99] = 5;
        vehicle.0[0x30] = 2;
        put32(&mut vehicle.0, 0x9c, 0x0004_0000);
        put_ptr(&mut vehicle.0, 0x20, model.as_ptr() as usize);
        put_ptr(&mut state, 0x898, vehicle.0.as_ptr() as usize);

        let mut seats = [0u8; 256];
        let seat_map = [0u16];
        let seat_pool = [seats.as_ptr() as usize, seats.len()];
        let reg = VEHICLE_REGISTRY - PED_POOL;
        put32(&mut globals, reg + 0x14, 1);
        put_ptr(&mut globals, reg + 0x20, seat_map.as_ptr() as usize);
        put_ptr(&mut globals, reg + 0x30, seat_pool.as_ptr() as usize);
        put32(&mut seats, 0x84, handle);
        assert_ne!(driver_for(base, player), Some(true)); // on foot, last car still recorded
        state[0x10] = 0x20;
        assert_eq!(driver_for(base, player), Some(true));
        put32(&mut model, 0x1dc, 5); // helicopter pilot
        assert_eq!(driver_for(base, player), Some(false));
        put32(&mut model, 0x1dc, 0);
        put32(&mut seats, 0x84, handle + 1); // passenger, another pool slot
        // Point the slot at a known second flag with a different generation.
        let flags = [0x8000_0000u32 | handle, 0];
        put_ptr(&mut pool, 0x28, flags.as_ptr() as usize);
        assert_ne!(driver_for(base, player), Some(true));
        assert_eq!(driver_for(base, 0), None);
    }
}
