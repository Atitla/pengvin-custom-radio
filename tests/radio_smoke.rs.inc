// Compiled with the SDK host fixture by smoke.py.
#[test]
fn radio_smoke() {
    use std::{
        ffi::c_void,
        sync::atomic::{AtomicBool, AtomicUsize, Ordering::*},
        time::Duration,
    };
    unsafe extern "C" {
        fn dlopen(name: *const i8, flags: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const i8) -> *mut c_void;
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Scenario {
        Off,
        Stock,
        OnFoot,
        NoReceiver,
        CarRetuning,
        OffWithIndex,
        Car,
        WrongKey,
        GamePaused,
        Headphones,
        Phone,
        Speaker,
        PersonalRetuning,
        DistantSpeaker,
        StockSpeaker,
        DespawnedSpeaker,
        UnpoweredSpeaker,
        StalePlayerStation,
    }
    use Scenario::*;

    static UNLOCKED: AtomicUsize = AtomicUsize::new(22);
    static SCENARIO: Mutex<Scenario> = Mutex::new(Off);
    static OPENED: AtomicUsize = AtomicUsize::new(0);
    static FLUSHED: AtomicUsize = AtomicUsize::new(0);
    static SAMPLES: AtomicUsize = AtomicUsize::new(0);
    // During the trigger test, advance the host clock by draining this many queued frames.
    static QUEUE: AtomicUsize = AtomicUsize::new(usize::MAX);
    static GAIN: AtomicUsize = AtomicUsize::new(0);
    static PAUSED: AtomicUsize = AtomicUsize::new(0);
    static CLOSED: AtomicUsize = AtomicUsize::new(0);
    static TITLES: Mutex<Vec<String>> = Mutex::new(Vec::new());
    // wheel mock functions inserted by smoke.py
    // WHEEL_MOCK
    static PREVIOUS: Mutex<Option<(actions::ActionFn, usize)>> = Mutex::new(None);
    static ACTION: Mutex<Option<(actions::ActionFn, usize)>> = Mutex::new(None);

    unsafe extern "C" fn resolve(name: Utf8) -> u64 {
        match unsafe { name.text(128) }.unwrap_or("") {
            "PLAYER::PLAYER_PED_ID" => 1,
            "PED::IS_PED_SITTING_IN_ANY_VEHICLE" => 2,
            "AUDIO::DOES_PLAYER_VEH_HAVE_RADIO" => 3,
            "AUDIO::IS_RADIO_RETUNING" => 4,
            "AUDIO::GET_RADIO_STATION_NAME" => 5,
            "AUDIO::GET_PLAYER_RADIO_STATION_INDEX" => 6,
            "AUDIO::_GET_LOCAL_PLAYER_RADIO_IS_ON" => 7,
            "MISC::GET_FRAME_TIME" => 8,
            "PED::GET_VEHICLE_PED_IS_USING" => 9,
            "AUDIO::_GET_ENTITY_RADIO_IS_ON" => 10,
            "AUDIO::GET_NUM_UNLOCKED_RADIO_STATIONS" => 11,
            "MISC::_GET_PAUSE_STATE_FLAGS" => 12,
            "AUDIO::_GET_PLAYER_RADIO_STATION_HASH" => 13,
            "AUDIO::_GET_ENTITY_RADIO_STATION" => 14,
            "ENTITY::DOES_ENTITY_EXIST" => 15,
            "ENTITY::IS_ENTITY_AN_OBJECT" => 16,
            "ENTITY::GET_ENTITY_COORDS" => 17,
            _ => 0,
        }
    }
    extern "C" fn exists(id: u64) -> bool {
        (1..=17).contains(&id)
    }
    extern "C" fn script() -> bool {
        true
    }
    unsafe extern "C" fn invoke(
        id: u64,
        args: *const u64,
        n: usize,
        out: *mut u64,
        cap: usize,
    ) -> bool {
        let state = *SCENARIO.lock().unwrap();
        let value = match id {
            1 if cap == 2 => {
                unsafe {
                    *out.add(1) = 42;
                }
                1
            }
            2 if n == 2 && unsafe { *args.add(1) } == 42 => matches!(
                state,
                Off | Stock | NoReceiver | CarRetuning | OffWithIndex | Car | WrongKey | GamePaused
            ) as u64,
            3 => (state != NoReceiver) as u64,
            4 => matches!(state, CarRetuning | PersonalRetuning) as u64,
            5 if n == 1 => {
                if unsafe { *args } == UNLOCKED.load(SeqCst) as u64 && state != WrongKey {
                    0x4d4f4446
                } else {
                    123
                }
            }
            6 => match state {
                Off => 255,
                Stock => 2,
                _ => UNLOCKED.load(SeqCst) as u64,
            },
            11 => UNLOCKED.load(SeqCst) as u64,
            12 if n == 0 => (state == GamePaused) as u64, // Paused with Custom Radio still powered.
            7 => matches!(state, Stock | Phone | PersonalRetuning | StalePlayerStation) as u64,
            8 => (1f32 / 60.).to_bits() as u64,
            9 if n == 3
                && cap == 2
                && unsafe { std::slice::from_raw_parts(args, 3) } == [1, 42, 0] =>
            {
                unsafe {
                    *out.add(1) = 77;
                }
                8
            }
            13 if n == 0 => {
                if state == StalePlayerStation {
                    123
                } else {
                    0x4d4f4446
                }
            }
            10 if n == 3 && unsafe { std::slice::from_raw_parts(args, 3) } == [1, 42, 0] => {
                (state == Headphones) as u64
            }
            10 if n == 3 && unsafe { std::slice::from_raw_parts(args, 3) } == [3, 99, 0] => {
                matches!(
                    state,
                    Speaker | DistantSpeaker | StockSpeaker | DespawnedSpeaker
                ) as u64
            }
            14 if n == 2 && unsafe { std::slice::from_raw_parts(args, 2) } == [1, 42] => 0x4d4f4446,
            14 if n == 2 && unsafe { std::slice::from_raw_parts(args, 2) } == [3, 99] => {
                if state == StockSpeaker {
                    123
                } else {
                    0x4d4f4446
                }
            }
            15 | 16 if n == 2 && unsafe { std::slice::from_raw_parts(args, 2) } == [3, 99] => {
                (state != DespawnedSpeaker) as u64
            }
            17 if n == 3 && cap == 2 => {
                let x = if unsafe { *args } == 1 {
                    0f32
                } else if state == DistantSpeaker {
                    45.0
                } else {
                    21.0
                };
                unsafe { *out.add(1) = 0 };
                x.to_bits() as u64
            }
            10 if n == 3 && unsafe { std::slice::from_raw_parts(args, 3) } == [8, 77, 0] => {
                (!matches!(state, Off | OffWithIndex)) as u64
            }
            _ => return false,
        };
        unsafe {
            *out = value;
        }
        true
    }
    static REBOUND: AtomicUsize = AtomicUsize::new(0);
    static SHORTCUTS: AtomicUsize = AtomicUsize::new(0);
    static NOTIFICATIONS: AtomicBool = AtomicBool::new(false);
    const NOTIFICATIONS_ID: u32 = 3;
    const SHORTCUTS_ID: u32 = 4;
    const SHUFFLE_ID: u32 = 5;
    static SHUFFLE: AtomicBool = AtomicBool::new(false);
    static VOLUME: AtomicUsize = AtomicUsize::new(60);
    unsafe extern "C" fn binding(
        _: usize,
        id: u32,
        key: *mut actions::KeyChord,
        pad: *mut actions::PadChord,
    ) -> bool {
        let vk = match id {
            1 => input::VK_RIGHT,
            2 if REBOUND.load(SeqCst) != 0 => input::VK_G,
            2 => input::VK_LEFT,
            _ => return false,
        };
        unsafe {
            *key = actions::KeyChord::new(vk, input::MOD_CTRL);
            *pad = actions::PadChord::UNBOUND;
        }
        true
    }
    unsafe extern "C" fn display(_: usize, _: u32, buf: *mut u8, cap: usize) -> usize {
        let text = b"Ctrl+G";
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), buf, cap.min(text.len())) };
        text.len()
    }
    unsafe extern "C" fn register(_: usize, desc: *const ActionDesc) -> u32 {
        let d = unsafe { &*desc };
        let callback = d.callback.map(|f| (f, d.user));
        let ctrl = |vk| actions::KeyChord::new(vk, input::MOD_CTRL);
        match unsafe { d.id.text(64) } {
            Some("next_track")
                if d.default_pad.buttons == 0 && d.default_key == ctrl(input::VK_RIGHT) =>
            {
                *ACTION.lock().unwrap() = callback;
                1
            }
            Some("previous_track")
                if d.default_pad.buttons == 0 && d.default_key == ctrl(input::VK_LEFT) =>
            {
                *PREVIOUS.lock().unwrap() = callback;
                2
            }
            _ => 0,
        }
    }
    unsafe extern "C" fn boolean(
        _: usize,
        key: Utf8,
        _: Utf8,
        _: Utf8,
        default: bool,
        _: Option<config::ConfigBoolFn>,
        _: usize,
    ) -> u32 {
        match unsafe { key.text(64) } {
            Some("gameplay_notifications") => {
                NOTIFICATIONS.store(default, SeqCst);
                return NOTIFICATIONS_ID;
            }
            Some("dpad_shortcuts") => {
                SHORTCUTS.store(default as usize, SeqCst);
                return SHORTCUTS_ID;
            }
            Some("shuffle") => {
                SHUFFLE.store(default, SeqCst);
                return SHUFFLE_ID;
            }
            _ => (),
        }
        1
    }
    unsafe extern "C" fn integer(
        _: usize,
        _: Utf8,
        _: Utf8,
        _: Utf8,
        _: i64,
        _: i64,
        _: i64,
        _: i64,
        _: Option<config::ConfigIntFn>,
        _: usize,
    ) -> u32 {
        2
    }
    extern "C" fn enabled(_: usize, id: u32) -> bool {
        match id {
            NOTIFICATIONS_ID => NOTIFICATIONS.load(SeqCst),
            SHORTCUTS_ID => SHORTCUTS.load(SeqCst) != 0,
            SHUFFLE_ID => SHUFFLE.load(SeqCst),
            _ => true,
        }
    }
    extern "C" fn set_bool(_: usize, id: u32, value: bool) -> bool {
        if id != SHUFFLE_ID {
            return false;
        }
        SHUFFLE.store(value, SeqCst);
        true
    }
    extern "C" fn volume(_: usize, _: u32) -> i64 {
        VOLUME.load(SeqCst) as i64
    }
    extern "C" fn set_int(_: usize, id: u32, value: i64) -> bool {
        if id != 2 || !(0..=100).contains(&value) {
            return false;
        }
        VOLUME.store(value as usize, SeqCst);
        true
    }
    unsafe extern "C" fn open(_: usize, rate: u32, channels: u16, gain: f32) -> u32 {
        let valid = rate == 48000 && channels == 2 && gain == 0.6;
        if valid {
            OPENED.fetch_add(1, SeqCst);
        }
        u32::from(valid)
    }
    unsafe extern "C" fn write(_: usize, _: u32, data: *const f32, n: usize) -> usize {
        let accepted = n.min(256);
        let pcm = unsafe { std::slice::from_raw_parts(data, accepted) };
        if pcm.iter().any(|s| s.abs() > 0.001) {
            SAMPLES.fetch_add(accepted, SeqCst);
        }
        if QUEUE.load(SeqCst) != usize::MAX {
            QUEUE.fetch_add(accepted / 2, SeqCst);
        }
        accepted
    }
    unsafe extern "C" fn queued(_: usize, _: u32) -> usize {
        let frames = QUEUE.load(SeqCst);
        if frames != usize::MAX {
            return frames;
        }
        // Hold both tracks while testing previous and next.
        if CLOSED.load(SeqCst) < 2 && SAMPLES.load(SeqCst) > 106_000 {
            5000
        } else {
            0
        }
    }
    unsafe extern "C" fn gain(_: usize, _: u32, value: f32) {
        GAIN.store((100.0 * value).round() as usize, SeqCst);
    }
    unsafe extern "C" fn pause(_: usize, _: u32, b: bool) -> bool {
        PAUSED.store(b as usize, SeqCst);
        true
    }
    unsafe extern "C" fn flush(_: usize, _: u32) -> bool {
        if QUEUE.load(SeqCst) != usize::MAX {
            QUEUE.store(0, SeqCst);
        }
        FLUSHED.fetch_add(1, SeqCst);
        true
    }
    unsafe extern "C" fn close(_: usize, _: u32) {
        CLOSED.fetch_add(1, SeqCst);
    }
    unsafe extern "C" fn toast(_: usize, text: Utf8, _: u32) {
        TITLES
            .lock()
            .unwrap()
            .push(unsafe { text.text(512) }.unwrap_or("").into());
    }
    let log = MockLog::new();
    let mut host = mock_host_api(&log);
    let minor = std::env::var("RADIO_TEST_ABI").unwrap();
    host.size = match minor.as_str() {
        "4" => std::mem::offset_of!(HostApi, register_command),
        "5" => std::mem::offset_of!(HostApi, title_dir),
        "6" => std::mem::offset_of!(HostApi, phone),
        "7" => std::mem::offset_of!(HostApi, files),
        "8" => std::mem::offset_of!(HostApi, calls),
        "9" => size_of::<HostApi>(),
        _ => panic!("unsupported test ABI"),
    } as u32;
    assert_eq!(std::mem::offset_of!(HostApi, register_command), 1216);
    let unlocked: usize = std::env::var("RADIO_TEST_UNLOCKED").unwrap().parse().unwrap();
    UNLOCKED.store(unlocked, SeqCst);
    setup();
    host.memory.read = read_mem;
    host.memory.write = write_mem;
    host.memory.call_win64 = call;
    host.hooks.stage_entry = stage;
    host.mod_dir = Utf8::new("mods/custom-radio");
    host.natives.resolve = resolve;
    host.natives.exists = exists;
    host.natives.invoke = invoke;
    host.natives.on_script_thread = script;
    host.config.register_bool = boolean;
    host.config.register_int = integer;
    host.config.get_bool = enabled;
    host.config.get_int = volume;
    host.config.set_int = set_int;
    host.config.set_bool = set_bool;
    host.actions.register = register;
    host.actions_ext.get_binding = binding;
    host.actions_ext.format_binding = display;
    host.audio.stream_open = open;
    host.audio.stream_write = write;
    host.audio.stream_queued = queued;
    host.audio.stream_set_volume = gain;
    host.audio.stream_set_paused = pause;
    host.audio.stream_flush = flush;
    host.audio.stream_close = close;
    host.toast = toast;
    let mut cb = ModCallbacks::default();
    let lib = unsafe { dlopen(c"./libcustom_radio.so".as_ptr(), 2) };
    assert!(!lib.is_null());
    let sym = unsafe { dlsym(lib, c"pengvin_mod_entry".as_ptr()) };
    assert!(!sym.is_null());
    let entry: EntryFn = unsafe { std::mem::transmute(sym) };
    assert!(!unsafe { entry(&host, &mut cb) });
    host.title_image_size = 0x0b06d000;
    host.title_timestamp = 1794606036;
    let original = snapshot();
    // Reject a changed title before hooks or registry changes.
    let site = BASE + 0x530d5e0;
    put(site, &[0]);
    assert!(!unsafe { entry(&host, &mut cb) });
    setup();
    // Let the save finish loading before trying to publish a station.
    assert!(unsafe { entry(&host, &mut cb) });
    UNLOCKED.store(unlocked - 1, SeqCst);
    unsafe { cb.tick.unwrap()(cb.user, 0, 0.02, true) };
    assert_eq!(snapshot(), original);
    UNLOCKED.store(unlocked, SeqCst);
    unsafe { cb.tick.unwrap()(cb.user, 1, 0.02, true) };
    assert_ne!(snapshot(), original);
    unsafe { cb.shutdown.unwrap()(cb.user) };
    assert_eq!(snapshot(), original);

    // Refuse a second copy of WKTT even when the unlocked count is valid.
    let duplicate = BASE + 0x18000 + 21 * 0x500 + 0x400;
    num(duplicate + 8, 0x8aa15692);
    num(duplicate + 12, 22000);
    assert!(unsafe { entry(&host, &mut cb) });
    unsafe { cb.tick.unwrap()(cb.user, 0, 0.02, true) };
    assert_eq!(snapshot(), original);
    unsafe { cb.shutdown.unwrap()(cb.user) };
    setup();
    for offset in [0x40, 0x840, 0x964] {
        FAIL.store(MANAGER + offset, SeqCst);
        assert!(unsafe { entry(&host, &mut cb) }, "{:?}", log.entries());
        unsafe {
            cb.tick.unwrap()(cb.user, 0, 0.02, true);
            cb.shutdown.unwrap()(cb.user);
        }
        assert_eq!(FAIL.load(SeqCst), 0, "{:?}", log.entries());
        assert_eq!(snapshot(), original);
    }
    assert!(unsafe { entry(&host, &mut cb) }, "{:?}", log.entries());
    let tick = |state, count| {
        *SCENARIO.lock().unwrap() = state;
        for i in 0..count {
            unsafe {
                (cb.tick.unwrap())(cb.user, i, 0.02, true);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    // Finish shutdown before asserting, even if a check panics.
    let result = std::panic::catch_unwind(|| {
        assert_eq!(SHORTCUTS.load(SeqCst), 1);
        assert!(NOTIFICATIONS.load(SeqCst));
        NOTIFICATIONS.store(false, SeqCst);
        // No gameplay ticks or row selection changes between these renders.
        draw(&cb);
        assert!(TITLES.lock().unwrap().is_empty());
        REBOUND.store(1, SeqCst);
        draw(&cb);
        assert_eq!(
            TITLES.lock().unwrap().pop().as_deref(),
            Some("Custom Radio · Previous song — Ctrl+G")
        );
        draw(&cb);
        assert!(TITLES.lock().unwrap().is_empty());
        tick(Off, 3);
        let table = snapshot();
        let gap = 0x40 + unlocked * 8;
        assert_eq!(&table[0x40..gap], &original[0x40..gap]);
        assert_eq!(
            &table[gap..gap + 8],
            &NEW.to_le_bytes(),
            "{:?}",
            log.entries()
        );
        assert_eq!(
            &table[gap + 8..0x40 + 142 * 8],
            &original[gap..0x40 + 141 * 8]
        );
        assert_eq!(&table[0x840..0x844], &142u32.to_le_bytes());
        assert_eq!(&table[0x964..], &(unlocked as u32 + 1).to_le_bytes());
        check_label();
        draw(&cb);
        assert!(LOGO.load(SeqCst) > 30);
        assert_eq!(ART.load(SeqCst), 0);
        let opacity = || *OPACITY.lock().unwrap();
        let dimmed = [0.5, 0.5, 0.8];
        let normal = [1., 0.88, 1.];
        assert_eq!(opacity(), dimmed);
        check_scroll(&cb);
        assert_eq!(SAMPLES.load(SeqCst), 0);

        // The empty-folder notice follows the live toggle on each tune-in.
        tick(Car, 4);
        assert!(TITLES.lock().unwrap().is_empty());
        tick(Off, 4);
        NOTIFICATIONS.store(true, SeqCst);
        tick(Car, 4);
        assert_eq!(
            TITLES.lock().unwrap().pop().as_deref(),
            Some("Custom Radio · Music folder is empty")
        );
        NOTIFICATIONS.store(false, SeqCst);

        std::fs::create_dir("mods/Custom Radio Music/album").unwrap();
        std::fs::write("mods/Custom Radio Music/album/00.mp3", b"broken").unwrap();
        let formats = ["wav", "flac", "mp3", "ogg", "m4a", "aac"];
        for (i, ext) in formats.iter().enumerate() {
            std::fs::copy(
                format!("tone.{ext}"),
                format!("mods/Custom Radio Music/album/{i} L’été à Liège.{ext}"),
            )
            .unwrap();
        }
        tick(Stock, 115);
        assert_eq!(SAMPLES.load(SeqCst), 0);
        tick(OffWithIndex, 4); // Off, but retaining the custom index
        assert_eq!(SAMPLES.load(SeqCst), 0);
        tick(Car, 10);
        assert!(SAMPLES.load(SeqCst) > 106_000);
        // Audio and the progress bar work while track announcements are muted.
        assert!(TITLES.lock().unwrap().is_empty());
        draw(&cb);
        assert_eq!(opacity(), normal);
        let bar = BAR.lock().unwrap().clone();
        assert_eq!(bar.len(), 3);
        assert!((bar[0].0 + bar[0].2 / 2. - 960.).abs() < 0.1);
        assert!((bar[0].1 - (148. + 58.)).abs() < 0.1);
        // 106k accepted stereo samples minus 5k queued frames is half the WAV.
        assert!((bar[2].2 / bar[1].2 - 0.5).abs() < 0.005);
        let (label, x, align) = TIME.lock().unwrap().clone().unwrap();
        assert_eq!(label, "0:01 / 0:02");
        assert!(x > bar[1].0 + bar[1].2 && align == 2);
        let (title, center, top) = TRACK_TITLE.lock().unwrap().clone().unwrap();
        assert_eq!(title, "0 L'ete a Liege");
        assert!((center - 960.).abs() < 0.1);
        assert!(top > bar[0].1 + 26.); // 16 px text and 10 px vertical padding
        let sample = |buttons| {
            let mut pad = Pad {
                buttons,
                ..Pad::default()
            };
            unsafe { cb.on_gamepad.unwrap()(cb.user, 0, true, &mut pad) }
        };
        let left = input::PAD_DPAD_LEFT;
        let up = input::PAD_DPAD_UP;
        let down = input::PAD_DPAD_DOWN;
        let menu = input::PAD_MENU;
        let hints = || HINTS.lock().unwrap().clone();
        assert_eq!(hints(), ["D-pad Left", "+ Up/Down", "Volume 60%", "+ Menu", "Shuffle OFF"]);
        assert_eq!(sample(left), 0);
        assert_eq!(sample(left | up), up);
        tick(Car, 2);
        draw(&cb);
        assert_eq!(volume(0, 2), 65);
        assert_eq!(GAIN.load(SeqCst), 65);
        assert_eq!(hints()[2], "Volume 65%");
        assert_eq!(sample(left | down), down);
        tick(Car, 2);
        assert_eq!(volume(0, 2), 60);
        assert_eq!(GAIN.load(SeqCst), 60);
        assert_eq!(sample(left | menu), menu);
        tick(Car, 1);
        assert_eq!(sample(left | menu), menu);
        assert_eq!(sample(menu), menu); // Release Left first without opening Pause.
        assert_eq!(sample(0), 0);
        tick(Car, 2);
        draw(&cb);
        assert_eq!(hints()[4], "Shuffle ON");
        assert_eq!(TRACK_TITLE.lock().unwrap().as_ref().unwrap().0, title);
        assert_eq!(CLOSED.load(SeqCst), 0);
        // The settings menu can change either value independently.
        SHUFFLE.store(false, SeqCst);
        VOLUME.store(100, SeqCst);
        draw(&cb);
        assert_eq!(hints()[4], "Shuffle OFF");
        assert_eq!(sample(left), 0);
        assert_eq!(sample(left | up), up);
        tick(Car, 1);
        assert_eq!(volume(0, 2), 100);
        VOLUME.store(60, SeqCst);
        for (open, enabled) in [(false, true), (true, false)] {
            WHEEL_OPEN.store(open, SeqCst);
            SHORTCUTS.store(enabled as usize, SeqCst);
            tick(Car, 1);
            draw(&cb);
            assert!(hints().is_empty());
            assert_eq!(sample(left), 0);
            assert_eq!(sample(left | menu | down), 0);
            assert_eq!(sample(0), 0);
        }
        SHORTCUTS.store(1, SeqCst);
        tick(Car, 1);
        draw(&cb);
        assert_eq!(hints()[2], "Volume 60%");
        // Reload a save with no unlocks and return to the newer one. The
        // original installation snapshot must not constrain the live index.
        if unlocked > 22 {
            let newer = snapshot();
            let carousel = CONTEXT + 0x3000 + 3 * 0x400;
            let mut older = newer.clone();
            older[0x40 + 22 * 8..0x40 + (unlocked + 1) * 8].rotate_right(8);
            older[0x964..].copy_from_slice(&23u32.to_le_bytes());
            for (count, registry) in [(22, &older), (unlocked, &newer)] {
                put(MANAGER, registry);
                UNLOCKED.store(count, SeqCst);
                num(carousel + 0x1c4, count as u32 + 3);
                tick(Car, 2);
                draw(&cb);
                assert_eq!(snapshot(), *registry);
                assert_eq!(BAR.lock().unwrap().len(), 3, "missing bar after loading {count} stations");
                assert_eq!(TRACK_TITLE.lock().unwrap().as_ref().unwrap().0, title);
            }
        }
        // Start halfway through the WAV and hear 2048 output frames at each speed.
        QUEUE.store(5000, SeqCst);
        let mut pad = Pad { buttons: input::PAD_DPAD_LEFT, ..Pad::default() };
        let input = |pad: &mut Pad, connected| unsafe {
            cb.on_gamepad.unwrap()(cb.user, 0, connected, pad)
        };
        input(&mut pad, true);
        let mut position = 48000.0;
        for (lt, rt, connected, speed) in [
            (0., 1., true, 10.),
            (1., 0., true, -10.),
            (1., 0., false, 1.),
        ] {
            pad.left_trigger = lt;
            pad.right_trigger = rt;
            input(&mut pad, connected);
            if connected {
                assert_eq!((pad.left_trigger, pad.right_trigger), (0., 0.));
            }
            tick(Car, 2);
            assert!(QUEUE.load(SeqCst) >= 4000);
            assert_eq!(GAIN.load(SeqCst), if connected { 9 } else { 60 });
            QUEUE.fetch_sub(2048, SeqCst);
            tick(Car, 2);
            draw(&cb);
            position += 2048.0 * speed;
            let bar = BAR.lock().unwrap();
            assert!((bar[2].2 / bar[1].2 - position / 96000.).abs() < 0.005);
        }
        assert_eq!(FLUSHED.load(SeqCst), 3);
        QUEUE.store(usize::MAX, SeqCst);
        // Scroll the custom tile one cell away while audio is still playing.
        let tile_x = CONTEXT + 0x3000 + 6 * 0x400 + 0x120;
        put(tile_x, &906f32.to_le_bytes());
        draw(&cb);
        assert!(TIME.lock().unwrap().is_none());
        assert!(TRACK_TITLE.lock().unwrap().is_none());
        assert!(BAR.lock().unwrap().is_empty());
        assert!(hints().is_empty());
        assert_eq!(sample(left), 0);
        assert_eq!(sample(left | menu | up), 0);
        assert_eq!(sample(0), 0);
        put(tile_x, &1030f32.to_le_bytes());
        for state in [
            Off,
            Stock,
            OnFoot,
            NoReceiver,
            CarRetuning,
            OffWithIndex,
            WrongKey,
            GamePaused,
        ] {
            tick(state, 4);
            assert_eq!(PAUSED.load(SeqCst), 1);
            draw(&cb);
            match state {
                Off | OffWithIndex | OnFoot | NoReceiver => assert_eq!(opacity(), dimmed),
                Stock | CarRetuning | WrongKey => assert_eq!(opacity(), normal),
                GamePaused => assert_eq!(opacity(), [0.; 3]),
                _ => unreachable!(),
            }
            assert!(TIME.lock().unwrap().is_none());
            assert!(TRACK_TITLE.lock().unwrap().is_none());
            assert!(BAR.lock().unwrap().is_empty());
            tick(Car, 4);
            assert_eq!(PAUSED.load(SeqCst), 0);
        }
        // The script passes the radio object's two-cell handle through RCX.
        let ctx = BASE + 0x5000;
        ptr(ctx, ctx + 32);
        num(ctx + 16, 3);
        ptr(ctx + 32, 3);
        ptr(ctx + 40, 99);
        let mut regs = Regs {
            rcx: ctx as u64,
            ..Default::default()
        };
        unsafe { SPEAKER.lock().unwrap().unwrap()(0, &mut regs) };
        // Headphones, phone, and a nearby stereo all share playback and art.
        for state in [Headphones, Phone, Speaker] {
            tick(OnFoot, 4);
            assert_eq!(PAUSED.load(SeqCst), 1);
            LOGO.store(0, SeqCst);
            draw(&cb);
            assert!(LOGO.load(SeqCst) > 30);
            tick(state, 5);
            assert_eq!(PAUSED.load(SeqCst), 0, "source {state:?}");
            draw(&cb);
            assert_eq!(opacity(), normal);
            assert!(TIME.lock().unwrap().is_some());
            assert_eq!(TRACK_TITLE.lock().unwrap().as_ref().unwrap().0, "0 L'ete a Liege");
        }
        assert_eq!(GAIN.load(SeqCst), 30); // half of the configured 60% at 21 m
        tick(Phone, 4);
        assert_eq!(GAIN.load(SeqCst), 60);
        // Retuning, out of range, stock station, despawn, power off, stale ped hash.
        for state in [
            PersonalRetuning,
            DistantSpeaker,
            StockSpeaker,
            DespawnedSpeaker,
            UnpoweredSpeaker,
            StalePlayerStation,
        ] {
            tick(Speaker, 4);
            assert_eq!(PAUSED.load(SeqCst), 0);
            tick(state, 4);
            assert_eq!(PAUSED.load(SeqCst), 1, "source {state:?}");
        }
        tick(Headphones, 4);
        std::thread::sleep(Duration::from_millis(450));
        assert_eq!(PAUSED.load(SeqCst), 1);
        assert!(TITLES.lock().unwrap().is_empty());
        NOTIFICATIONS.store(true, SeqCst);
        tick(Car, 4);
        for face in [input::PAD_X, input::PAD_B] {
            assert_eq!(sample(face), 0);
            assert_eq!(sample(face | left), 0);
            assert_eq!(sample(0), 0);
        }
        assert_eq!(sample(left), 0);
        for _ in 0..4 {
            assert_eq!(sample(left | input::PAD_X), input::PAD_X);
        }
        tick(Car, 4);
        assert!(TITLES.lock().unwrap().last().unwrap().ends_with("5 L'ete a Liege"));
        draw(&cb);
        assert_eq!(TRACK_TITLE.lock().unwrap().as_ref().unwrap().0, "5 L'ete a Liege");
        let before_next = TITLES.lock().unwrap().len();
        assert_eq!(sample(left), 0);
        assert_eq!(sample(left | input::PAD_B), input::PAD_B);
        assert_eq!(sample(0), 0);
        let mut checked_cover = false;
        for _ in 0..24 {
            tick(Car, 1);
            draw(&cb);
            if !checked_cover && ART.load(SeqCst) != 0 {
                // Power off with the same cover still uploaded and index retained.
                assert_eq!(opacity(), normal);
                let before = ART.load(SeqCst);
                tick(OffWithIndex, 1);
                draw(&cb);
                assert!(ART.load(SeqCst) > before);
                assert_eq!(opacity(), dimmed);
                checked_cover = true;
            }
        }
        assert!(ART.load(SeqCst) > 0, "{:?}", log.entries());
        let titles = TITLES.lock().unwrap().clone();
        assert!(titles[before_next].ends_with("0 L'ete a Liege"));
        println!("Track notifications: {:?}", &titles[..titles.len().min(9)]);
        assert!(
            log.entries()
                .iter()
                .any(|(_, line)| line.contains("First stream write accepted 256 samples"))
        );
        assert!(
            log.entries()
                .iter()
                .any(|(_, line)| line.contains("Skipping") && line.contains("00.mp3"))
        );
        for i in 0..formats.len() {
            assert!(
                titles.iter().any(|s| s.ends_with(&format!("{i} L'ete a Liege"))),
                "missing {}",
                formats[i]
            );
        }
        assert!(SAMPLES.load(SeqCst) > 90000);
        std::fs::remove_dir_all("mods/Custom Radio Music/album").unwrap();
        tick(Car, 60);
        let after = SAMPLES.load(SeqCst);
        tick(Car, 6);
        LOGO.store(0, SeqCst);
        draw(&cb);
        assert!(LOGO.load(SeqCst) > 30);
        assert_eq!(SAMPLES.load(SeqCst), after);
        assert!(TRACK_TITLE.lock().unwrap().is_none());
    });
    unsafe {
        (cb.shutdown.unwrap())(cb.user);
    }
    result.unwrap();
    assert_eq!(snapshot(), original);
    assert_eq!(OPENED.load(SeqCst), CLOSED.load(SeqCst));
    assert_eq!(FLUSHED.load(SeqCst), CLOSED.load(SeqCst) + 3);

    // A full stock rebuild can happen on a save change. A station still
    // present in a partially updated table must never be inserted twice.
    *SCENARIO.lock().unwrap() = Off;
    assert!(unsafe { entry(&host, &mut cb) });
    unsafe { cb.tick.unwrap()(cb.user, 0, 0.02, true) };
    let published = snapshot();
    num(MANAGER + 0x840, 141);
    num(MANAGER + 0x964, unlocked as u32);
    let partial = snapshot();
    unsafe { cb.tick.unwrap()(cb.user, 1, 0.02, true) };
    assert_eq!(snapshot(), partial);
    for frame in 2..=9 {
        put(MANAGER, &original);
        unsafe { cb.tick.unwrap()(cb.user, frame, 0.02, true) };
        if frame < 9 {
            assert_eq!(snapshot(), published);
        } else {
            assert_eq!(snapshot(), original, "allocation limit");
        }
    }
    unsafe { cb.shutdown.unwrap()(cb.user) };

    // An unlocked template can lose its hidden flag, and extra unlocked
    // stations can retain theirs. Keep the 22 ordinary stations intact.
    if unlocked >= 23 {
        let flags = |i: usize| BASE + 0x18000 + i * 0x500 + 0x401;
        put(flags(32), &[0]);
        put(flags(22), &[16]);
        assert!(unsafe { entry(&host, &mut cb) });
        unsafe { cb.tick.unwrap()(cb.user, 0, 0.02, true) };
        assert_eq!(snapshot(), published);
        unsafe { cb.shutdown.unwrap()(cb.user) };
        assert_eq!(snapshot(), original);
        put(flags(32), &[16]);
        put(flags(22), &[0]);
    }

    for offset in [0x40, 0x840, 0x964] {
        assert!(unsafe { entry(&host, &mut cb) });
        unsafe { cb.tick.unwrap()(cb.user, 0, 0.02, true) };
        FAIL.store(MANAGER + offset, SeqCst);
        unsafe { cb.shutdown.unwrap()(cb.user) };
        assert_eq!(snapshot(), published, "shutdown rollback");
        put(MANAGER, &original);
    }

    // A changed hidden slot also invalidates the snapshot, even if ours is intact.
    *SCENARIO.lock().unwrap() = Off;
    assert!(unsafe { entry(&host, &mut cb) });
    unsafe { cb.tick.unwrap()(cb.user, 0, 0.02, true) };
    let hidden = MANAGER + 0x40 + 120 * 8;
    ptr(hidden, NEW + 0x200);
    let modified = snapshot();
    unsafe { cb.shutdown.unwrap()(cb.user) };
    assert_eq!(snapshot(), modified);
    put(MANAGER, &original);

    // A save applied late can move our station while the game is running.
    assert!(unsafe { entry(&host, &mut cb) });
    unsafe { cb.tick.unwrap()(cb.user, 0, 0.02, true) };
    let slot = 0x40 + unlocked * 8;
    let published = snapshot();
    // A save can update the counts and station pointers in separate ticks.
    num(MANAGER + 0x964, 0);
    unsafe { cb.tick.unwrap()(cb.user, 1, 0.02, true) };
    LOGO.store(0, SeqCst);
    draw(&cb);
    assert_eq!(LOGO.load(SeqCst), 0);
    put(MANAGER, &published);
    put(MANAGER + slot, &published[slot + 8..slot + 16]);
    unsafe { cb.tick.unwrap()(cb.user, 2, 0.02, true) };
    ptr(MANAGER + slot + 8, NEW);
    num(MANAGER + 0x964, unlocked as u32 + 2);
    UNLOCKED.store(unlocked + 1, SeqCst);
    let carousel = CONTEXT + 0x3000 + 3 * 0x400;
    num(carousel + 0x1c4, unlocked as u32 + 4);
    let moved = snapshot();
    *SCENARIO.lock().unwrap() = Car;
    TITLES.lock().unwrap().clear();
    NOTIFICATIONS.store(true, SeqCst);
    for frame in 1..=5 {
        unsafe { cb.tick.unwrap()(cb.user, frame, 0.02, true) };
        std::thread::sleep(Duration::from_millis(20));
    }
    LOGO.store(0, SeqCst);
    draw(&cb);
    unsafe { cb.shutdown.unwrap()(cb.user) };
    assert!(LOGO.load(SeqCst) > 30, "missing tile after live unlock");
    assert_eq!(snapshot(), moved);
    assert_eq!(TITLES.lock().unwrap().pop().as_deref(), Some("Custom Radio · Music folder is empty"));
    put(MANAGER, &original);
    UNLOCKED.store(unlocked, SeqCst);

    // Never restore our snapshot over another mod's later change.
    *SCENARIO.lock().unwrap() = Off;
    assert!(unsafe { entry(&host, &mut cb) });
    unsafe { cb.tick.unwrap()(cb.user, 0, 0.02, true) };
    ptr(MANAGER + 0x40 + unlocked * 8, NEW + 0x100);
    let changed = snapshot();
    unsafe {
        cb.tick.unwrap()(cb.user, 1, 0.02, true);
        cb.shutdown.unwrap()(cb.user)
    };
    assert_eq!(snapshot(), changed);
    assert!(
        log.entries()
            .iter()
            .any(|(_, line)| line.contains("radio registry changed"))
    );
    assert_eq!(LOCKED.load(SeqCst), 0);
    assert_eq!(LOCK_ERRORS.load(SeqCst), 0);
}
