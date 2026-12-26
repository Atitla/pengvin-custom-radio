// A synthetic station table, label object and scrollable widget tree.
// Only the test process sees these addresses, which index a zero-filled Vec.
use crate::hooks::{HookCallback, Regs};
const BASE: usize = 0x1_4000_0000;
const MANAGER: usize = BASE + 0x10000;
const NEW: usize = BASE + 0x51000;
const CONTEXT: usize = BASE + 0x64000;
static IMAGE: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static LOCKED: AtomicUsize = AtomicUsize::new(0);
static LOCK_ERRORS: AtomicUsize = AtomicUsize::new(0);
static FAIL: AtomicUsize = AtomicUsize::new(0);
static POS: Mutex<Vec<f32>> = Mutex::new(Vec::new());
static LOGO: AtomicUsize = AtomicUsize::new(0);
static ART: AtomicUsize = AtomicUsize::new(0);
static SPEAKER: Mutex<Option<HookCallback>> = Mutex::new(None);
static LABELS: Mutex<Option<(HookCallback, HookCallback)>> = Mutex::new(None);
static LAYOUT: Mutex<Option<(HookCallback, HookCallback)>> = Mutex::new(None);
fn put(addr: usize, data: &[u8]) {
    IMAGE.lock().unwrap()[addr - BASE..addr - BASE + data.len()].copy_from_slice(data);
}
fn ptr(addr: usize, v: usize) {
    put(addr, &v.to_le_bytes());
}
fn num(addr: usize, v: u32) {
    put(addr, &v.to_le_bytes());
}
fn snapshot() -> Vec<u8> {
    IMAGE.lock().unwrap()[MANAGER - BASE..MANAGER - BASE + 0x968].to_vec()
}
unsafe extern "C" fn read_mem(addr: usize, out: *mut u8, len: usize) -> bool {
    let image = IMAGE.lock().unwrap();
    let Some(bytes) = image
        .get(addr.wrapping_sub(BASE)..)
        .and_then(|b| b.get(..len))
    else {
        return false;
    };
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, len) };
    true
}
unsafe extern "C" fn write_mem(addr: usize, data: *const u8, len: usize) -> bool {
    if LOCKED.load(SeqCst) != 1 {
        LOCK_ERRORS.fetch_add(1, SeqCst);
        return false;
    }
    if FAIL.compare_exchange(addr, 0, SeqCst, SeqCst).is_ok() {
        return false;
    }
    if ![
        (MANAGER + 0x40, 142 * 8),
        (MANAGER + 0x840, 4),
        (MANAGER + 0x964, 4),
    ]
    .contains(&(addr, len))
    {
        return false;
    }
    put(addr, unsafe { std::slice::from_raw_parts(data, len) });
    true
}
unsafe extern "C" fn call(
    addr: usize,
    args: *const u64,
    n: usize,
    out: *mut u64,
    _: *mut u32,
) -> bool {
    let a = unsafe { std::slice::from_raw_parts(args, n) };
    let v = match addr - BASE {
        0x4b40 | 0x4d9dab0 if a == [(BASE + 0xaad44e0) as u64] => {
            let acquire = usize::from(addr == BASE + 0x4b40);
            if LOCKED.swap(acquire, SeqCst) == acquire {
                LOCK_ERRORS.fetch_add(1, SeqCst);
            }
            0
        }
        0x4f97130 if a == [0x660] => NEW as u64,
        0x1984410 if n == 2 && a[0] == NEW as u64 => {
            let d = unsafe { std::slice::from_raw_parts(a[1] as *const u8, 80) };
            if d[8..12] != 0x4d4f4446u32.to_le_bytes()
                || d[1] & 0x3c != 0
                || d[12..16] != ((UNLOCKED.load(SeqCst) as u32 + 2) * 1000).to_le_bytes()
            {
                return false;
            }
            a[0]
        }
        0x242ecb0 if a == [NEW as u64] => 0,
        0x12ac20 => WHEEL_OPEN.load(SeqCst) as u64,
        _ => return false,
    };
    unsafe { *out = v };
    true
}
unsafe extern "C" fn stage(
    _: usize,
    addr: usize,
    data: *const u8,
    len: usize,
    before: Option<HookCallback>,
    after: Option<HookCallback>,
    _: usize,
    gate: *const u64,
) -> bool {
    if gate.is_null()
        || unsafe { std::slice::from_raw_parts(data, len) }
            != &IMAGE.lock().unwrap()[addr - BASE..addr - BASE + len]
    {
        return false;
    }
    match (addr - BASE, len, before, after) {
        (0x4bf73e0, 5, Some(b), None) => *SPEAKER.lock().unwrap() = Some(b),
        (0x4ffe10, 5, Some(b), Some(a)) => *LABELS.lock().unwrap() = Some((b, a)),
        (0x530d5e0, 7, Some(b), Some(a)) => *LAYOUT.lock().unwrap() = Some((b, a)),
        _ => return false,
    }
    true
}
fn setup() {
    IMAGE.lock().unwrap().resize(0xb06d000, 0);
    include!("checks.rs");
    put(
        BASE + 0x4bf73e0,
        &[0x56, 0x48, 0x83, 0xec, 0x40, 0x83, 0x79, 0x10, 0],
    );
    ptr(BASE + 0xab5cdf8, MANAGER);
    num(MANAGER + 0x840, 141);
    let unlocked = UNLOCKED.load(SeqCst);
    num(MANAGER + 0x964, unlocked as u32);
    for i in 0..141 {
        let station = BASE + 0x18000 + i * 0x500;
        let desc = station + 0x400;
        ptr(MANAGER + 0x40 + i * 8, station);
        ptr(station + 0x360, desc);
        put(desc, &[0x10, if i >= unlocked { 16 } else { 0 }]);
        num(
            desc + 8,
            match i {
                20 => 0x8aa15692,
                32 => 0xc774fde1,
                _ => i as u32 + 1,
            },
        );
        num(desc + 12, (i as u32 + 2) * 1000);
    }
    if unlocked == 24 {
        // A newly visible station sorts before WKTT, pushing it to slot 21.
        let table = snapshot();
        let start = 0x40 + 20 * 8;
        put(MANAGER + start + 8, &table[start..start + 16]);
        put(MANAGER + start, &table[start + 16..start + 24]);
        num(BASE + 0x18000 + 22 * 0x500 + 0x400 + 12, 21500);
    }
    let slots = CONTEXT + 0x2000;
    num(CONTEXT + 0x12e4, 8);
    ptr(CONTEXT + 0x12e8, slots);
    let node = |i: usize| CONTEXT + 0x3000 + i * 0x400;
    for (i, (class, name)) in [
        (0x61a2c90, 0xf73ec61a),
        (0x61a2c90, 0x9809dd82),
        (0x61a2c90, 0x9cd9cb41),
        (0x631b060, 0x01d5b133),
        (0x6311690, 1),
        (0x6310470, 2),
        (0x6310470, 3),
        (0x619dba0, 0xfdfa48e7),
    ]
    .into_iter()
    .enumerate()
    {
        let w = node(i);
        ptr(slots + i * 8, w);
        ptr(w, BASE + class);
        num(w + 0x80, 0x2c790e9c);
        num(w + 0x130, i as u32);
        num(w + 0x134, name);
    }
    let root = CONTEXT + 0x18;
    // Include Custom Radio and the two cells used for wraparound.
    num(node(3) + 0x1c4, unlocked as u32 + 3);
    for (child, parent) in [(7, 6), (6, 5), (5, 3), (3, 4), (4, 8)] {
        ptr(
            node(child) + 0x70,
            if parent == 8 { root } else { node(parent) },
        );
        put(node(child) + 0x155, &[1]);
    }
    put(root + 0x155, &[1]);
    for (w, r) in [
        (root, [1920f32, 1080., 0., 0.]),
        (node(4), [612., 116., 654., 32.]),
        (node(3), [3092., 116., 530., 32.]),
        (node(6), [108., 108., 1030., 36.]),
    ] {
        put(
            w + 0x118,
            &r.into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>(),
        );
    }
}
fn check_label() {
    let (b, a) = LABELS.lock().unwrap().unwrap();
    let obj = BASE + 0x60000;
    ptr(obj, obj + 16);
    ptr(obj + 24, obj + 32);
    ptr(obj + 8, obj + 48);
    put(obj + 48, b"WKTT\0");
    let mut regs = Regs {
        rdx: 0x4d4f4446,
        rax: obj as u64,
        ..Default::default()
    };
    unsafe { b(0, &mut regs) };
    assert_eq!(regs.rdx, 0x8aa15692);
    unsafe {
        b(0, &mut regs);
        a(0, &mut regs)
    };
    assert_eq!(regs.rax, obj as u64);
    unsafe { a(0, &mut regs) };
    assert_ne!(regs.rax, obj as u64);
    let name = unsafe { *(regs.rax as *const usize).add(1) };
    assert_eq!(
        unsafe { std::ffi::CStr::from_ptr(name as *const i8) }.to_bytes(),
        b"Custom Radio"
    );
}
static WHEEL_OPEN: AtomicBool = AtomicBool::new(true);
// Capture tile, hint background and label opacity for each overlay frame.
static OPACITY: Mutex<[f32; 3]> = Mutex::new([0.; 3]);
static HINTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static BAR: Mutex<Vec<(f32, f32, f32)>> = Mutex::new(Vec::new());
static TIME: Mutex<Option<(String, f32, i32)>> = Mutex::new(None);
static TRACK_TITLE: Mutex<Option<(String, f32, f32)>> = Mutex::new(None);
unsafe extern "C" fn measure_text(_: usize, _: Utf8, _: f32, w: *mut f32, h: *mut f32) {
    unsafe {
        *w = 96.;
        *h = 16.;
    }
}
unsafe extern "C" fn draw_text(
    _: usize,
    x: f32,
    y: f32,
    label: Utf8,
    _: f32,
    _: f32,
    _: f32,
    _: f32,
    alpha: f32,
    align: i32,
) {
    let text = unsafe { label.text(128) }.unwrap_or_default();
    if align == 0 {
        OPACITY.lock().unwrap()[2] = alpha;
        HINTS.lock().unwrap().push(text.to_owned());
    } else if align == 1 {
        *TRACK_TITLE.lock().unwrap() = Some((text.to_owned(), x, y));
    } else {
        *TIME.lock().unwrap() = Some((text.to_owned(), x, align));
    }
}
unsafe extern "C" fn rect(
    _: usize,
    x: f32,
    y: f32,
    w: f32,
    _: f32,
    _: f32,
    _: f32,
    _: f32,
    alpha: f32,
    _: f32,
) {
    if y > 250. { // Separate shortcut row below the title.
        OPACITY.lock().unwrap()[1] = alpha;
        return;
    }
    if y > 148. {
        BAR.lock().unwrap().push((x, y, w));
        return;
    }
    OPACITY.lock().unwrap()[0] = alpha;
    if LOGO.fetch_add(1, SeqCst) == 0 {
        POS.lock().unwrap().push(x);
    }
}
unsafe extern "C" fn upload(
    _: usize,
    _: u64,
    p: *const u8,
    n: usize,
    w: *mut u32,
    h: *mut u32,
) -> i32 {
    if n < 24 || unsafe { std::slice::from_raw_parts(p, 8) } != b"\x89PNG\r\n\x1a\n" {
        return 0;
    }
    unsafe {
        *w = 256;
        *h = 256
    }
    1
}
unsafe extern "C" fn art(
    _: usize,
    _: u64,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    _: f32,
    _: f32,
    _: f32,
    alpha: f32,
    _: i32,
) -> i32 {
    OPACITY.lock().unwrap()[0] = alpha;
    if (x - 906.).abs() < 0.1
        && (y - 36.).abs() < 0.1
        && (w - 108.).abs() < 0.1
        && (h - 108.).abs() < 0.1
    {
        ART.fetch_add(1, SeqCst);
    }
    1
}
fn draw(cb: &ModCallbacks) {
    let mut o = dummy_overlay();
    *OPACITY.lock().unwrap() = [0.; 3];
    BAR.lock().unwrap().clear();
    HINTS.lock().unwrap().clear();
    *TIME.lock().unwrap() = None;
    *TRACK_TITLE.lock().unwrap() = None;
    o.text = draw_text;
    o.measure = measure_text;
    o.rect = rect;
    o.image_load_memory = upload;
    o.image_draw_memory = art;
    let mut regs = Regs {
        rcx: CONTEXT as u64,
        ..Default::default()
    };
    let (b, a) = LAYOUT.lock().unwrap().unwrap();
    unsafe {
        b(0, &mut regs);
        regs.rcx = 0;
        a(0, &mut regs);
        cb.overlay.unwrap()(cb.user, &o);
    }
}

// Use the same display positions as in the clip, scaled to a 1920px output.
fn check_scroll(cb: &ModCallbacks) {
    let node = |i: usize| CONTEXT + 0x3000 + i * 0x400;
    let pos =
        |n: usize, offset: f32| put(node(n) + 0x120, &(1030f32 + offset * 124.).to_le_bytes());
    let expect = |offset: Option<f32>| {
        LOGO.store(0, SeqCst);
        POS.lock().unwrap().clear();
        draw(cb);
        let x = POS.lock().unwrap().first().copied();
        assert_eq!(
            x.map(|v| v.round() as i32),
            offset.map(|f| (906. + 124. * f).round() as i32)
        );
    };
    // A different list length must still hide the overlay.
    let cells = UNLOCKED.load(SeqCst) as u32 + 3;
    for wrong in [cells - 1, cells + 1] {
        num(node(3) + 0x1c4, wrong);
        expect(None);
    }
    num(node(3) + 0x1c4, cells);
    // Overlay should survive a transient jump and missing binding.
    pos(6, -1.);
    expect(Some(-1.));
    pos(6, -0.65);
    expect(Some(-0.65));
    pos(6, -0.31);
    expect(Some(-0.31));
    pos(6, 1.);
    expect(Some(0.));
    ptr(node(7) + 0x178, 12);
    expect(Some(0.));
    ptr(node(7) + 0x178, 0);
    pos(6, 0.);
    expect(Some(0.));
    // List hidden by a different menu while holding valid widget geometry.
    put(node(3) + 0x155, &[0]);
    expect(None);
    put(node(3) + 0x155, &[1]);
    // Duplicate outside the viewport must not suppress the real tile.
    let slots = CONTEXT + 0x2000;
    for i in 0..5 {
        let cell = 8 + i * 3;
        for (j, (class, name)) in [(0x6310470, 2), (0x6310470, 3), (0x619dba0, 0xfdfa48e7)]
            .into_iter()
            .enumerate()
        {
            let index = cell + j;
            let w = node(index);
            ptr(slots + index * 8, w);
            ptr(w, BASE + class);
            ptr(w + 0x70, if j == 0 { node(3) } else { node(index - 1) });
            num(w + 0x80, 0x2c790e9c);
            num(w + 0x130, index as u32);
            num(w + 0x134, name);
            put(w + 0x155, &[1]);
        }
        let rect = [108f32, 108., 1030., 36.];
        put(
            node(cell + 1) + 0x118,
            &rect
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>(),
        );
        pos(cell + 1, 21.);
        ptr(node(cell + 2) + 0x178, if i == 0 { 0 } else { 99 });
    }
    num(CONTEXT + 0x12e4, 23);
    pos(6, -2.);
    expect(Some(-2.));
    // Custom's sprite recycled outside the viewport while four visible
    // broadcast tiles stay aligned. Test both ends and all five stock icons.
    pos(6, 21.);
    ptr(node(10) + 0x178, 99);
    for i in 0..4 {
        pos(9 + i * 3, i as f32 - 1.);
    }
    expect(Some(-2.));
    std::thread::sleep(Duration::from_millis(110));
    expect(Some(-2.));
    pos(21, -2.);
    expect(None);
    pos(18, 21.);
    expect(Some(2.));
    put(node(4) + 0x155, &[0]);
    expect(None);
    put(node(4) + 0x155, &[1]);
    num(CONTEXT + 0x12e4, 8);
    pos(6, 0.);
    expect(Some(0.));
}
