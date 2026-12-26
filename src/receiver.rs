//! Read-only radio queries for title 1.0.2.1. Called only on the script thread.
use std::sync::Mutex;
use std::time::{Duration, Instant};

use pengvin_mod::hooks::Natives;

use crate::station::{STATION_KEY, speakers};

type Entity = [u64; 2];
const SPEAKER_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Default)]
struct SpeakerScan {
    checked: Option<Instant>,
    level: Option<u8>,
}

pub struct Receiver {
    api: Natives,
    player: u64,
    vehicle: u64,
    seated: u64,
    vehicle_has_radio: u64,
    retuning: u64,
    station: u64,
    station_index: u64,
    unlocked_count: u64,
    local_power: u64,
    entity_power: u64,
    player_station: u64,
    entity_station: u64,
    exists: u64,
    object: u64,
    coords: u64,
    speakers: Mutex<SpeakerScan>,
    paused: u64,
    frame_time: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Disabled,
    WaitingForPlayer,
    Paused,
    Personal {
        local_on: bool,
        player_station: u32,
        ped_on: bool,
        ped_station: u32,
        retuning: bool,
    },
    Speaker(u8),
    Failed(&'static str),
    Car {
        has_radio: bool,
        retuning: bool,
        station: u32,
        index: u32,
        custom_index: u32,
        local_on: bool,
        car_on: bool,
    },
}

impl State {
    pub fn can_show_wheel(self) -> bool {
        matches!(
            self,
            Self::Car { .. } | Self::Personal { .. } | Self::Speaker(_)
        )
    }

    // The wheel can stay open on a stock station or during a retune.
    // Only receiver power should dim the tiles.
    pub fn powered(self) -> bool {
        match self {
            Self::Car { car_on, .. } => car_on,
            Self::Personal {
                local_on, ped_on, ..
            } => local_on || ped_on,
            Self::Speaker(_) => true,
            _ => false,
        }
    }

    pub fn gain(self) -> f32 {
        match self {
            Self::Speaker(percent) => f32::from(percent) / 100.0,
            _ => 1.0,
        }
    }

    pub fn is_custom_station(self) -> bool {
        match self {
            // Off can retain the custom index. Vehicle power decides, even if local power is off.
            Self::Car {
                has_radio: true,
                retuning: false,
                station: STATION_KEY,
                index,
                custom_index,
                car_on: true,
                ..
            } => index == custom_index,
            // Each power flag belongs to its own station query.
            Self::Personal {
                local_on,
                player_station,
                ped_on,
                ped_station,
                retuning: false,
            } => {
                (local_on && player_station == STATION_KEY)
                    || (ped_on && ped_station == STATION_KEY)
            }
            Self::Speaker(1..) => true,
            _ => false,
        }
    }
}

impl Receiver {
    pub fn resolve(api: Natives) -> Result<Self, String> {
        let find = |name| {
            api.resolve(name)
                .filter(|&id| api.exists(id))
                .ok_or_else(|| format!("Missing game function {name}"))
        };
        Ok(Self {
            api,
            player: find("PLAYER::PLAYER_PED_ID")?,
            vehicle: find("PED::GET_VEHICLE_PED_IS_USING")?,
            seated: find("PED::IS_PED_SITTING_IN_ANY_VEHICLE")?,
            vehicle_has_radio: find("AUDIO::DOES_PLAYER_VEH_HAVE_RADIO")?,
            retuning: find("AUDIO::IS_RADIO_RETUNING")?,
            station: find("AUDIO::GET_RADIO_STATION_NAME")?,
            unlocked_count: find("AUDIO::GET_NUM_UNLOCKED_RADIO_STATIONS")?,
            station_index: find("AUDIO::GET_PLAYER_RADIO_STATION_INDEX")?,
            local_power: find("AUDIO::_GET_LOCAL_PLAYER_RADIO_IS_ON")?,
            entity_power: find("AUDIO::_GET_ENTITY_RADIO_IS_ON")?,
            player_station: find("AUDIO::_GET_PLAYER_RADIO_STATION_HASH")?,
            entity_station: find("AUDIO::_GET_ENTITY_RADIO_STATION")?,
            exists: find("ENTITY::DOES_ENTITY_EXIST")?,
            object: find("ENTITY::IS_ENTITY_AN_OBJECT")?,
            speakers: Mutex::default(),
            coords: find("ENTITY::GET_ENTITY_COORDS")?,
            paused: find("MISC::_GET_PAUSE_STATE_FLAGS")?,
            frame_time: find("MISC::GET_FRAME_TIME")?,
        })
    }

    pub fn sample(&self, custom_index: u32) -> State {
        self.read(custom_index).unwrap_or_else(State::Failed)
    }

    // Both registration and playback check the script thread before querying the title.
    pub fn unlocked_count(&self) -> Result<u32, &'static str> {
        self.scalar(self.unlocked_count, "Station count unavailable")
    }

    pub fn station_index(&self) -> Result<u32, &'static str> {
        self.scalar(self.station_index, "radio index unavailable")
    }

    // SAFETY: These scalar queries take no arguments and return one cell.
    fn scalar(&self, id: u64, name: &'static str) -> Result<u32, &'static str> {
        unsafe { self.api.call::<1>(id, &[]) }
            .map(|[v]| v as u32)
            .ok_or(name)
    }

    fn flag(&self, id: u64, name: &'static str) -> Result<bool, &'static str> {
        Ok(self.scalar(id, name)? as u8 != 0)
    }

    // Entity handles occupy two cells. Pass false for optional third arguments.
    fn powered(&self, [lo, hi]: Entity) -> Option<bool> {
        unsafe { self.api.call::<1>(self.entity_power, &[lo, hi, 0]) }.map(|[v]| v as u8 != 0)
    }

    fn station_of(&self, entity: Entity) -> Option<u32> {
        unsafe { self.api.call::<1>(self.entity_station, &entity) }.map(|[v]| v as u32)
    }

    fn position(&self, [lo, hi]: Entity) -> Option<[f32; 3]> {
        let [xy, z] = unsafe { self.api.call::<2>(self.coords, &[lo, hi, 0]) }?;
        Some([xy as u32, (xy >> 32) as u32, z as u32].map(f32::from_bits))
    }

    fn speaker_level(&self, ped: Entity) -> Option<u8> {
        // Keep entity calls bounded even at high frame rates. Never cache the
        // player's own receiver, pause state, or vehicle power.
        let mut scan = self.speakers.lock().ok()?;
        if scan
            .checked
            .is_some_and(|at| at.elapsed() < SPEAKER_INTERVAL)
        {
            return scan.level;
        }
        scan.checked = Some(Instant::now());
        let listener = std::cell::LazyCell::new(|| self.position(ped));
        scan.level = speakers::handles()
            .into_iter()
            .filter(|&entity| self.is_custom_speaker(entity))
            .filter_map(|entity| {
                let [x, y, z] = (*listener)?;
                let [sx, sy, sz] = self.position(entity)?;
                speaker_gain((sx - x).hypot(sy - y).hypot(sz - z))
            })
            .max();
        scan.level
    }

    fn is_custom_speaker(&self, entity: Entity) -> bool {
        // Both object predicates accept the two handle cells and return a boolean.
        let check = |id| unsafe { self.api.call::<1>(id, &entity) }.is_some_and(|[v]| v as u8 != 0);
        check(self.exists)
            && check(self.object)
            && self.powered(entity) == Some(true)
            && self.station_of(entity) == Some(STATION_KEY)
    }

    fn read(&self, custom_index: u32) -> Result<State, &'static str> {
        if !self.api.on_script_thread() {
            return Err("script thread");
        }
        // Pause menus can keep rendering with a positive frame time.
        if self.flag(self.paused, "pause state")? {
            return Ok(State::Paused);
        }
        let frame_time = f32::from_bits(self.scalar(self.frame_time, "frame time")?);
        if !frame_time.is_finite() || frame_time <= 0.0 {
            return Ok(State::Paused);
        }
        // SAFETY: PLAYER_PED_ID returns a two-cell handle, which the seated query takes intact.
        let ped = unsafe { self.api.call::<2>(self.player, &[]) }.ok_or("player")?;
        if ped == [0; 2] {
            return Ok(State::WaitingForPlayer);
        }
        let [seated] = unsafe { self.api.call::<1>(self.seated, &ped) }.ok_or("seated")?;
        if seated as u8 != 0 && self.flag(self.vehicle_has_radio, "vehicle radio")? {
            self.vehicle_state(ped, custom_index)
        } else {
            // A bicycle has no receiver of its own.
            self.personal_or_speaker(ped)
        }
    }

    fn personal_or_speaker(&self, ped: Entity) -> Result<State, &'static str> {
        let retuning = self.flag(self.retuning, "retuning")?;
        let personal = State::Personal {
            retuning,
            local_on: self.flag(self.local_power, "local power")?,
            player_station: self.scalar(self.player_station, "player station")?,
            ped_on: self.powered(ped).ok_or("headphone power")?,
            ped_station: self.station_of(ped).ok_or("headphone station")?,
        };
        if retuning || personal.is_custom_station() {
            return Ok(personal);
        }
        Ok(self.speaker_level(ped).map_or(personal, State::Speaker))
    }

    fn vehicle_state(&self, [lo, hi]: Entity, custom_index: u32) -> Result<State, &'static str> {
        // SAFETY: Pass the ped and false, and reserve both vehicle result cells.
        let vehicle = unsafe { self.api.call::<2>(self.vehicle, &[lo, hi, 0]) }.ok_or("vehicle")?;
        if vehicle == [0; 2] {
            return Err("empty seated vehicle");
        }
        let car_on = self.powered(vehicle).ok_or("car power")?;
        let index = self.station_index()?;
        let station = if index <= custom_index {
            // SAFETY: The station query takes one valid index and returns a key.
            unsafe { self.api.call::<1>(self.station, &[u64::from(index)]) }
                .ok_or("station name")?[0] as u32
        } else {
            0
        };
        Ok(State::Car {
            has_radio: true,
            retuning: self.flag(self.retuning, "retuning")?,
            station,
            index,
            custom_index,
            local_on: self.flag(self.local_power, "local power")?,
            car_on,
        })
    }
}

fn speaker_gain(distance: f32) -> Option<u8> {
    if !(0.0..40.0).contains(&distance) {
        return None;
    }
    Some(((40.0 - distance) * 100.0 / 38.0).round().clamp(1.0, 100.0) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_power_must_match_its_own_station_and_retuning_mutes_both() {
        let selected = |local_on, ped_on, retuning| {
            State::Personal {
                local_on,
                player_station: STATION_KEY,
                ped_on,
                ped_station: 123,
                retuning,
            }
            .is_custom_station()
        };
        assert!(selected(true, false, false));
        assert!(!selected(false, true, false));
        assert!(!selected(true, true, true));
    }

    fn car_plays(station: u32, index: u32, car_on: bool) -> bool {
        State::Car {
            station,
            index,
            custom_index: 22,
            car_on,
            retuning: false,
            has_radio: true,
            local_on: false,
        }
        .is_custom_station()
    }

    #[test]
    fn only_a_powered_custom_receiver_can_play() {
        assert!(car_plays(STATION_KEY, 22, true));
        assert!(!car_plays(STATION_KEY, 22, false));
        assert!(!car_plays(123, 22, true));
        assert!(!car_plays(STATION_KEY, 10, true));
        assert!(!car_plays(0x077e9145, 255, false));
    }

    #[test]
    fn observed_car_retains_station_and_local_flag_through_power_cycle() {
        let states = [false, true, false].map(|power| car_plays(4_013_016_036, 10, power));
        assert_eq!(states, [false, false, false]);
    }

    #[test]
    fn speakers_fade_to_silence() {
        assert_eq!(speaker_gain(0.0), Some(100));
        assert_eq!(speaker_gain(21.0), Some(50));
        assert_eq!(speaker_gain(40.0), None);
        assert_eq!(speaker_gain(f32::NAN), None);
    }
}
