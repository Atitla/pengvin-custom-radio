// SPDX-License-Identifier: GPL-3.0-or-later
// Adapted from PengVIn's ABI 1.4 SDK tests (bd66bed). The current SDK no longer
// ships this fixture. Compile against its public types to check the layout.
use pengvin_mod::{
    actions::{ActionDesc, ActionsApi, ActionsExtApi},
    audio::AudioApi,
    config::ConfigApi,
    events::{EventsApi, WorldApi},
    gpu::GpuExtApi,
    hooks::{HooksApi, MemoryApi, MemoryExtApi, NativesApi},
    input::{InputApi, Pad},
    layers::TextureLayersApi,
    overlay::Overlay,
    *,
};
use std::sync::Mutex;

// Unused callbacks still need valid, correctly typed function pointers.
macro_rules! stubs {
    ($($name:ident($($arg:ident),*);)*) => {$(
        extern "C" fn $name<R: Default, $($arg),*>( $(_: $arg),* ) -> R {
            R::default()
        }
    )*};
}
stubs! {
    stub0();
    stub1(A);
    stub2(A, B);
    stub3(A, B, C);
    stub4(A, B, C, D);
    stub5(A, B, C, D, E);
    stub6(A, B, C, D, E, F);
    stub7(A, B, C, D, E, F, G);
    stub8(A, B, C, D, E, F, G, H);
    stub9(A, B, C, D, E, F, G, H, I);
    stub10(A, B, C, D, E, F, G, H, I, J);
    stub11(A, B, C, D, E, F, G, H, I, J, K);
}

struct MockLog {
    entries: Mutex<Vec<(LogLevel, String)>>,
}

impl MockLog {
    fn new() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
        }
    }

    fn entries(&self) -> Vec<(LogLevel, String)> {
        self.entries.lock().unwrap().clone()
    }
}

unsafe extern "C" fn stub_log(ctx: usize, level: u8, msg: Utf8) {
    let log = unsafe { &*(ctx as *const MockLog) };
    let text = unsafe { msg.text(4096) }.unwrap_or("<invalid>").to_owned();
    log.entries
        .lock()
        .unwrap()
        .push((LogLevel::from_u8(level), text));
}
fn mock_host_api(log: &MockLog) -> HostApi {
    HostApi {
        abi_version: ABI_VERSION,
        size: size_of::<HostApi>() as u32,
        title_base: 0x1_4000_0000,
        title_image_size: 0x10_0000,
        title_timestamp: 0x5555_1234,
        mod_id: Utf8::new("test-mod"),
        data_dir: Utf8::new("/tmp/test-mod"),
        ctx: std::ptr::from_ref(log) as usize,
        log: stub_log,
        toast: stub3,
        actions: ActionsApi {
            ctx: 0,
            register: stub2,
        },
        config: ConfigApi {
            ctx: 0,
            register_bool: stub7,
            register_int: stub10,
            register_float: stub10,
            register_choice: stub9,
            register_button: stub6,
            get_bool: stub2,
            set_bool: stub3,
            get_int: stub2,
            set_int: stub3,
            get_float: stub2,
            set_float: stub3,
            get_choice: stub2,
            set_choice: stub3,
        },
        natives: NativesApi {
            resolve: stub1,
            exists: stub1,
            invoke: stub5,
            on_script_thread: stub0,
            script_thread: stub0,
        },
        memory: MemoryApi {
            read: stub3,
            write: stub3,
            is_readable: stub2,
            find_pattern: stub3,
            call_win64: stub5,
            title_tls_block: stub0,
            win32_tid: stub0,
        },
        hooks: HooksApi {
            ctx: 0,
            stage_patch: stub5,
            stage_entry: stub8,
            stage_call: stub8,
            install_detour: stub6,
            remove_detour: stub2,
            trampoline_for: stub1,
            alloc_near_stub: stub2,
        },
        input: InputApi {
            ctx: 0,
            focus: stub2,
            block_title: stub2,
            is_key_down: stub1,
            pad_state: stub2,
            pad_vendor: stub1,
            pointer_pos: stub2,
            set_cursor_visible: stub2,
            window_focused: stub0,
        },
        audio: AudioApi {
            ctx: 0,
            clip_play_file: stub4,
            clip_play_pcm: stub7,
            clip_set_volume: stub3,
            clip_stop: stub2,
            clip_is_playing: stub2,
            stream_open: stub4,
            stream_write: stub4,
            stream_queued: stub2,
            stream_set_volume: stub3,
            stream_set_paused: stub3,
            stream_flush: stub2,
            stream_close: stub2,
            spatial_set_listener: stub5,
            spatial_play_at: stub11,
            spatial_move_voice: stub5,
            spatial_set_volume: stub3,
            spatial_set_filter: stub3,
            spatial_stop_voice: stub2,
            spatial_is_playing: stub2,
            register_apu_tap: stub3,
            unregister_apu_tap: stub2,
        },
        events: EventsApi {
            ctx: 0,
            subscribe: stub4,
            unsubscribe: stub2,
            emit: stub4,
        },
        world: WorldApi {
            ctx: 0,
            watch_files: stub3,
            unwatch_files: stub2,
            register_vfs_override: stub5,
            unregister_vfs_override: stub2,
            register_pre_upscale: stub3,
            unregister_pre_upscale: stub2,
        },
        mod_dir: Utf8::new("/tmp/mods/test-mod"),
        actions_ext: ActionsExtApi {
            ctx: 0,
            is_down: stub2,
            get_binding: stub4,
            format_binding: stub4,
        },
        memory_ext: MemoryExtApi {
            ctx: 0,
            run_guarded: stub5,
            current_script_thread: stub1,
            register_script_observer: stub3,
            unregister_script_observer: stub2,
            patch_live: stub5,
            output_size: stub3,
        },
        gpu_ext: GpuExtApi {
            ctx: 0,
            set_external_overlay: stub3,
            card_grab_set_notify: stub3,
            card_grab_last_extent: stub3,
            card_grab_request_cropped: stub4,
            card_grab_has_ready: stub1,
            card_grab_take_cropped: stub3,
            tex_set_enabled: stub2,
            tex_enabled: stub1,
            tex_set_mask_colours_styled: stub7,
            tex_set_eye_scope: stub2,
            tex_set_eye_colour: stub4,
            tex_set_player_eye: stub3,
            tex_private_eye_texture: stub1,
            tex_register_custom_bc7: stub6,
            tex_bump_custom_bc7: stub2,
        },
        fibers: ext::FibersApi::unsupported(0),
        draw2d: ext::Draw2dApi::unsupported(0),
        input_ext: ext::InputExtApi::unsupported(0),
        natives_ext: ext::NativesExtApi::unsupported(0),
        texture_layers: TextureLayersApi::unsupported(0),
        screens: screens::ScreensApi::unsupported(0),
        programs: programs::ProgramsApi::unsupported(0),
        register_command: None,
        title_dir: Utf8::empty(),
        session: session::SessionApi::unsupported(0),
        regions: regions::RegionsApi::unsupported(0),
        detours: detours::DetoursApi::unsupported(0),
        code: code::CodeApi::unsupported(0),
        input_more: input::InputMoreApi::unsupported(0),
        pause_menu: pause::PauseMenuApi::unsupported(0),
        native_watch: native_watch::NativeWatchApi::unsupported(0),
        keyboard: keyboard::KeyboardApi::unsupported(0),
        net: net::HostNetApi::unsupported(0),
        saves: saves::SavesApi::unsupported(0),
        detours_more: detours::DetoursMoreApi::unsupported(0),
        window: window::WindowApi::unsupported(0),
        http: net::HttpApi::unsupported(0),
        phone: phone::PhoneApi::unsupported(0),
        files: files::FilesApi::unsupported(0),
        calls: calls::CallsApi::unsupported(0),
    }
}

fn dummy_overlay() -> Overlay {
    Overlay {
        size: size_of::<Overlay>() as u32,
        ctx: 0,
        width: 1920.0,
        height: 1080.0,
        rect: stub10,
        outline: stub11,
        line: stub10,
        text: stub10,
        measure: stub5,
        image: stub10,
        push_clip: stub5,
        pop_clip: stub1,
        canvas_create: stub3,
        canvas_update: stub5,
        canvas_draw: stub10,
        canvas_destroy: stub2,
        image_add: stub10,
        image_release: stub2,
        image_load_memory: stub6,
        image_draw_memory: stub11,
        image_release_memory: stub2,
        canvas_update_rect: stub9,
        canvas_draw_add: stub10,
        circle: stub9,
        triangle: stub11,
        rect_gradient: stub6,
        draw_mesh: stub6,
    }
}
