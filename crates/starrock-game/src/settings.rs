//! The title's graphics settings offered to the player (the settings file
//! and the menu over the game, `starrock_hle::settings`): where each lies in
//! the title's settings block, its type, the values offered, and when a
//! change reaches the picture.
//!
//! The block (0x6F8 bytes) is the one `frame_settings_mgr_apply` takes
//! and makes current: a profile part at +0x10 and the system part at
//! +0x450, whose graphics part is at +0x460, its advanced graphics part
//! at +0x4E0 and its video part at +0x628. Offsets here are of the
//! block, as read in the title's code.
//!
//! Labels and descriptions are what the menu shows (in upper case) and the
//! file's comments say: short, and in the player's words.

/// The size of a settings block.
pub const BLOCK_SIZE: usize = 0x6F8;

/// How a field is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One byte, 0 or 1.
    Bool,
    U32,
    I32,
    F32,
}

/// What an option sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A field of the title's settings block, at this offset.
    Field { at: usize, kind: Kind },
    /// The render size while an upscaler of ours answers the title's, as
    /// a part of the output size (`apps/engine` `fsr_render_size`).
    UpscalerScale,
    /// The driver's low latency mode (`starrock_gpu::reflex`): 0 off, 1 on,
    /// 2 on with boost.
    Reflex,
    /// What answers the title's upscaler (`starrock_gpu::dlss`): 0 the
    /// title's own, 1 DLSS, 2 FSR.
    Upscaler,
    /// The upscaled picture's sharpening (`starrock_gpu::sharpen`): 0 off
    /// to 1.
    Sharpening,
    /// The pictures frame generation makes to each of the title's frames
    /// (`starrock_gpu::dlssfg`): 0 none, 1 to 5.
    FrameGeneration,
    /// What generates them (`starrock_gpu::dlssfg`): 1 DLSS, 2 FSR.
    FrameGenerator,
    /// Optional DLSS multi-frame generation plug-in, loaded at startup.
    MfgUnlocker,
    /// Start the presentation window in borderless fullscreen.
    Fullscreen,
    /// Reclaim idle system-memory allocations sooner.
    MemorySaver,
    /// The levels below the title's choice every streamed texture is asked
    /// for (`starrock_gpu::cardmem` `ask_texture_drop`): 0 to 2.
    TextureDetail,
    /// Whether the title's ray tracing runs on the card
    /// (`starrock_gpu::ask_ray_tracing`): 0 off, 1 on. Asked before the
    /// device is made.
    RayTracing,
    /// A size, two u32 fields of the title's settings block: the width at
    /// `width_at`, the height at `height_at`. Its choices' values are
    /// [`size`]'s.
    OutputSize { width_at: usize, height_at: usize },
}

impl Target {
    /// What the layer does with one of its own options left at default,
    /// short, for the menu and the log; `None` for a field of the title's,
    /// whose default is the title's value.
    pub const fn layer_default(self) -> Option<&'static str> {
        match self {
            Target::Field { .. } | Target::OutputSize { .. } => None,
            Target::Upscaler => Some("DLSS, else FSR"),
            Target::UpscalerScale => Some("performance"),
            Target::Sharpening => Some("off"),
            Target::Reflex => Some("on"),
            Target::Fullscreen | Target::FrameGeneration | Target::MfgUnlocker => Some("off"),
            Target::FrameGenerator => Some("DLSS, else FSR"),
            Target::TextureDetail => Some("full"),
            Target::RayTracing => Some("on"),
            Target::MemorySaver => Some("auto, on with 32 GB RAM or less"),
        }
    }

    /// Whether it sets fields of the title's settings block (else it is one
    /// of the layer's own options).
    pub const fn in_block(self) -> bool {
        match self {
            Target::Field { .. } | Target::OutputSize { .. } => true,
            Target::UpscalerScale
            | Target::Reflex
            | Target::Upscaler
            | Target::Sharpening
            | Target::FrameGeneration
            | Target::Fullscreen
            | Target::MemorySaver
            | Target::MfgUnlocker
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::RayTracing => false,
        }
    }
}

/// A size as one number, a [`Choice`]'s value for [`Target::OutputSize`]:
/// width x 65536 + height. Both sides are below 65536, so the number is
/// below 2^32 and an f64 holds it exactly; [`size_of`] gives the two back.
pub const fn size(width: u32, height: u32) -> f64 {
    (width as u64 * 65536 + height as u64) as f64
}

/// The width and the height of a number made by [`size`].
pub fn size_of(v: f64) -> (u32, u32) {
    let n = v as u64;
    ((n >> 16) as u32, (n & 0xFFFF) as u32)
}

/// When a changed value reaches the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// While it runs: the title does not list the field among those
    /// whose change needs a restart (`frame_settings_needs_restart_cmp`),
    /// and the change goes the way the title's own changes go (its
    /// settings manager's set, then its commit at the manager's update).
    Now,
    /// While it runs, by the title's frame reset: the title lists the
    /// field among those whose change it keeps apart
    /// (`frame_settings_needs_restart_cmp`). Its settings manager's set
    /// puts such a change into its restart-pending block and asks for a
    /// frame reset; at the next frame boundary the render thread commits
    /// the block, gives the alias pool back, runs the 48 callbacks that
    /// make the targets, pools and passes again from the current
    /// settings, and builds the pool anew (the frame reset).
    /// The change goes to the same set as one that takes
    /// effect at once.
    Reset,
    /// At the next start, for the reason given: the field's only reader
    /// runs once. The file's value (or the environment's) is put in at the
    /// title's first settings apply.
    Start(&'static str),
}

/// The tab of the menu and the section of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The output size, the frame rate and the picture's gamma.
    Display,
    /// Upscaling, sharpening, anti-aliasing, motion blur and textures.
    Picture,
    /// Frame generation and the driver's low latency mode.
    Frames,
    /// The title's ray-traced shadows and its ray-tracing structures; their
    /// effect on this host is not known.
    RayTracing,
    /// The title's other quality fields; their effect on this host is not
    /// known.
    GameQuality,
}

impl Page {
    /// Every page, in the menu's order.
    pub const ALL: [Page; 5] =
        [Page::Display, Page::Picture, Page::Frames, Page::RayTracing, Page::GameQuality];
}

/// One value offered: its text in the file and the menu, and the number
/// stored (as the field's kind; for one of the layer's own options, as its
/// [`Target`] says).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub text: &'static str,
    pub value: f64,
}

/// One option of the file and the menu.
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// The file's key (ours, not the title's); the option's name in the log.
    pub key: &'static str,
    pub page: Page,
    pub label: &'static str,
    /// What it does, in a sentence or two.
    pub about: &'static str,
    pub target: Target,
    pub choices: &'static [Choice],
    pub when: When,
    /// An environment variable that sets the same thing and wins over
    /// the file.
    pub env: Option<&'static str>,
}

/// Keys files written before held, of fields no reader of was found
/// (`desired_fps` +0x49C, `graphics_quality_preset` +0x4AC,
/// `texture_quality` +0x4D4, `sharpen_intensity` +0x5B4): no longer
/// offered, and passed over without a word where an older file has them.
pub const RETIRED: &[&str] =
    &["desired_fps", "graphics_quality_preset", "texture_quality", "sharpen_intensity"];

const fn c(text: &'static str, value: f64) -> Choice {
    Choice { text, value }
}

const SWITCH: &[Choice] = &[c("off", 0.0), c("on", 1.0)];
/// The title's quality levels (its enum table 0x146D70D18 also has
/// Custom 4 and Special 5, which are not offered).
const QUALITY: &[Choice] = &[c("low", 0.0), c("medium", 1.0), c("high", 2.0), c("ultra", 3.0)];

const fn field(at: usize, kind: Kind) -> Target {
    Target::Field { at, kind }
}

/// A field of the title's whose effect on this host is not known, on
/// `page`.
#[allow(clippy::too_many_arguments)]
const fn untested(
    page: Page,
    key: &'static str,
    label: &'static str,
    about: &'static str,
    at: usize,
    kind: Kind,
    choices: &'static [Choice],
    when: When,
) -> Setting {
    Setting { key, page, label, about, target: field(at, kind), choices, when, env: None }
}

/// One of the title's ray-tracing fields.
const fn rt(
    key: &'static str,
    label: &'static str,
    about: &'static str,
    at: usize,
    kind: Kind,
    choices: &'static [Choice],
    when: When,
) -> Setting {
    untested(Page::RayTracing, key, label, about, at, kind, choices, when)
}

/// One of the title's other quality fields.
const fn quality(
    key: &'static str,
    label: &'static str,
    about: &'static str,
    at: usize,
    kind: Kind,
    choices: &'static [Choice],
    when: When,
) -> Setting {
    untested(Page::GameQuality, key, label, about, at, kind, choices, when)
}

/// Every option, page by page in the menu's order, and in each page in the
/// order the menu and the file have them. Left out of the title's
/// graphics, advanced graphics and video parts: what the layer's
/// presentation decides on this host (adapter and output, the other
/// resolutions, refresh rate, the window, triple buffering), the HDR
/// fields (the layer's swap chain is not an HDR one), and the fields no
/// reader of was found ([`RETIRED`]).
pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "resolution",
        page: Page::Display,
        label: "Resolution",
        about: "Output size on next launch. Ultrawide 3440x1440 and 5120x1440 require Series X. Other ultrawide and 16:10 modes are experimental.",
        // video.resolutionFullscreen: frame_settings_fill_device_cfg copies
        // it into the device config and takes the mode of that size from
        // the title's own fixed list (these five sizes; one not in it
        // becomes a listed one there, while the frame resets take the
        // setting as it is). rdev_init makes the window and the back
        // buffers at the config's size, once; nothing makes the back
        // buffers again for a changed size.
        target: Target::OutputSize { width_at: 0x654, height_at: 0x658 },
        choices: &[
            c("3840x2400", size(3840, 2400)),
            c("3840x2160", size(3840, 2160)),
            c("7680x2160", size(7680, 2160)),
            c("5120x2160", size(5120, 2160)),
            c("5120x1440", size(5120, 1440)),
            c("3440x1440", size(3440, 1440)),
            c("2880x1800", size(2880, 1800)),
            c("2560x1600", size(2560, 1600)),
            c("2560x1440", size(2560, 1440)),
            c("1920x1080", size(1920, 1080)),
            c("1664x936", size(1664, 936)),
            c("1280x720", size(1280, 720)),
        ],
        when: When::Start("the game makes its window and back buffers at this size once"),
        env: Some("STARROCK_RESOLUTION"),
    },
    Setting {
        key: "fullscreen",
        page: Page::Display,
        label: "Fullscreen",
        about: "Fill the monitor with a borderless window. Changes immediately in game. Alt+Enter also toggles it.",
        target: Target::Fullscreen,
        choices: &[c("off", 0.0), c("on", 1.0)],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "frame_rate",
        page: Page::Display,
        label: "Frame rate limit",
        about: "Frames a second the game aims for; its game clock steps in time with it. Unlimited \
                runs as fast as the PC can.",
        // video.frameRateLimit: frame_settings_apply_display_q makes the
        // target interval and the game timer's least step from it at
        // every apply; it takes 1000 as no limit. Also given to the
        // presentation's pacing (`starrock_gpu::frame::ask_rate`).
        target: field(0x660, Kind::U32),
        choices: &[
            c("30", 30.0),
            c("40", 40.0),
            c("60", 60.0),
            c("90", 90.0),
            c("120", 120.0),
            c("144", 144.0),
            c("unlimited", 1000.0),
        ],
        when: When::Now,
        env: Some("STARROCK_FRAME_RATE"),
    },
    Setting {
        key: "sync_interval",
        page: Page::Display,
        label: "Sync interval",
        about: "Screen refreshes a frame. It sets the frame rate only while the frame rate limit \
                is 0.",
        // video.vSync: frame_settings_target_fps.
        target: field(0x664, Kind::U32),
        choices: &[c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0)],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "gamma",
        page: Page::Display,
        label: "Gamma",
        about: "The picture's gamma. 15 is the game's own, a gamma of 2.4; each step moves it by \
                about 0.05.",
        // graphics.gamma: frame_render_settings_init_q at the renderer's
        // start, and frame_settings_listener_gamma_q, a listener of the
        // settings manager's, at every apply that changes it (gamma x
        // 0.0533 + 1.6).
        target: field(0x490, Kind::U32),
        choices: &[
            c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("5", 5.0), c("6", 6.0), c("7", 7.0),
            c("8", 8.0), c("9", 9.0), c("10", 10.0), c("11", 11.0), c("12", 12.0), c("13", 13.0), c("14", 14.0),
            c("15", 15.0), c("16", 16.0), c("17", 17.0), c("18", 18.0), c("19", 19.0), c("20", 20.0), c("21", 21.0),
            c("22", 22.0), c("23", 23.0), c("24", 24.0), c("25", 25.0), c("26", 26.0), c("27", 27.0), c("28", 28.0),
            c("29", 29.0), c("30", 30.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "upscaler",
        page: Page::Picture,
        label: "Upscaler",
        about: "What upscales the picture: NVIDIA DLSS, or AMD FSR (FSR 4 on the cards that have \
                it, else FSR 3.1). Off: the game's own, which draws at two thirds of the output \
                size.",
        target: Target::Upscaler,
        choices: &[c("off", 0.0), c("dlss", 1.0), c("fsr", 2.0)],
        when: When::Reset,
        env: Some("STARROCK_UPSCALER"),
    },
    Setting {
        key: "upscaler_mode",
        page: Page::Picture,
        label: "Upscaler mode",
        about: "How large DLSS or FSR draws, each side a part of the output's: quality 0.667, \
                balanced 0.58, performance 0.5, ultra performance 0.333.",
        target: Target::UpscalerScale,
        choices: &[
            c("quality", 2.0 / 3.0),
            c("balanced", 0.58),
            c("performance", 0.5),
            c("ultra performance", 1.0 / 3.0),
        ],
        when: When::Reset,
        env: Some("STARROCK_UPSCALER_SCALE"),
    },
    Setting {
        key: "upscaler_sharpening",
        page: Page::Picture,
        label: "Sharpening",
        about: "Sharpens the upscaled picture: FSR's own under FSR, NVIDIA Image Scaling under \
                DLSS. None with the game's own upscaler, whose sharpening never runs with ours.",
        target: Target::Sharpening,
        choices: &[
            c("off", 0.0),
            c("0.1", 0.1),
            c("0.2", 0.2),
            c("0.3", 0.3),
            c("0.4", 0.4),
            c("0.5", 0.5),
            c("0.6", 0.6),
            c("0.7", 0.7),
            c("0.8", 0.8),
            c("0.9", 0.9),
            c("1", 1.0),
        ],
        when: When::Now,
        env: Some("STARROCK_SHARPENING"),
    },
    Setting {
        key: "scaling_mode",
        page: Page::Picture,
        label: "Render scale",
        about: "The size the game's own upscaler draws at, a part of the output size. Its default \
                is 1/1, the output's own size. Not used while DLSS or FSR upscales.",
        // advancedGraphics.scalingMode: frame_render_ratio_by_mode_q.
        target: field(0x594, Kind::I32),
        choices: &[
            c("1/1", 0.0),
            c("1/2", 1.0),
            c("2/3", 2.0),
            c("3/4", 3.0),
            c("4/5", 4.0),
            c("5/6", 5.0),
            c("7/8", 6.0),
            c("9/10", 7.0),
            c("11/12", 8.0),
            c("14/15", 9.0),
            c("29/30", 10.0),
        ],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "taa",
        page: Page::Picture,
        label: "Anti-aliasing (TAA)",
        about: "The game's temporal anti-aliasing, which smooths jagged edges: 0 turns it off, 1 \
                or 2 on. 1 is the game's own.",
        // graphics.taa: frame_settings_apply_sharpen_taa_fsr (> 0, == 1).
        target: field(0x4CC, Kind::I32),
        choices: &[c("0", 0.0), c("1", 1.0), c("2", 2.0)],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur",
        page: Page::Picture,
        label: "Motion blur",
        about: "The game's motion blur.",
        // advancedGraphics.motionBlur: frame_settings_apply_motion_blur.
        target: field(0x56C, Kind::Bool),
        choices: SWITCH,
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur_limit",
        page: Page::Picture,
        label: "Motion blur limit",
        about: "The longest the motion blur gets. 16 is the game's own.",
        // advancedGraphics.motionBlurLimit: read every frame by
        // frame_settings_apply_motion_blur.
        target: field(0x570, Kind::F32),
        choices: &[c("4", 4.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("24", 24.0), c("32", 32.0)],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "motion_blur_scale",
        page: Page::Picture,
        label: "Motion blur strength",
        about: "How long the motion blur is, as a factor. 1 is the game's own.",
        target: field(0x574, Kind::F32),
        choices: &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0)],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "texture_detail",
        page: Page::Picture,
        label: "Texture detail",
        about: "Streamed textures one or two levels coarser, at every distance. Each level down \
                takes about three quarters off the nearest textures' memory: for a card whose \
                memory fills.",
        target: Target::TextureDetail,
        choices: &[c("full", 0.0), c("1 level down", 1.0), c("2 levels down", 2.0)],
        when: When::Now,
        env: Some("STARROCK_TEXTURE_DETAIL"),
    },
    Setting {
        key: "frame_generation",
        page: Page::Frames,
        label: "Frame generation",
        about: "Pictures added between game frames. DLSS offers up to 6x where supported. FSR \
                offers 2x. Needs DLSS or FSR upscaling.",
        target: Target::FrameGeneration,
        choices: &[c("off", 0.0), c("2x", 1.0), c("3x", 2.0), c("4x", 3.0), c("5x", 4.0), c("6x", 5.0)],
        when: When::Now,
        env: Some("STARROCK_FRAME_GENERATION"),
    },
    Setting {
        key: "memory_saver",
        page: Page::Display,
        label: "Memory Saver",
        about: "Releases unused system memory sooner. Auto turns this on with 32 GB of installed RAM or less.",
        target: Target::MemorySaver,
        choices: SWITCH,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "frame_generator",
        page: Page::Frames,
        label: "Frame generator",
        about: "What makes those pictures: NVIDIA DLSS frame generation (RTX 40 and 50 cards) or \
                AMD FSR's (any card). Either works with either upscaler.",
        target: Target::FrameGenerator,
        choices: &[c("dlss", 1.0), c("fsr", 2.0)],
        when: When::Now,
        env: Some("STARROCK_FRAME_GENERATOR"),
    },
    Setting {
        key: "mfg_unlocker",
        page: Page::Frames,
        label: "MFG Unlocker",
        about: "Loads the optional DLSS Multi Frame Generation plug-in. Choose DLSS as your frame generator and select a multiplier. Available levels depend on your card and driver.",
        target: Target::MfgUnlocker,
        choices: SWITCH,
        when: When::Start("the plug-in loads before graphics initialization"),
        env: None,
    },
    Setting {
        key: "reflex",
        page: Page::Frames,
        label: "NVIDIA Reflex",
        about: "Starts each frame as late as the card allows, so what the pad does shows sooner. \
                Boost also keeps the card at its top clock. NVIDIA cards only.",
        target: Target::Reflex,
        choices: &[c("off", 0.0), c("on", 1.0), c("boost", 2.0)],
        when: When::Now,
        env: Some("STARROCK_REFLEX"),
    },
    Setting {
        key: "ray_tracing",
        page: Page::RayTracing,
        label: "Ray tracing",
        about: "Off: no ray-traced shadows, light or reflections. Faster, but rooms get darker and \
                reflections show the sky.",
        target: Target::RayTracing,
        choices: SWITCH,
        when: When::Start("the card's ray tracing is set up before the game's device is made"),
        env: Some("STARROCK_RT"),
    },
    rt("rt_directional_shadows", "Ray-traced sun shadows", "Ray-traced shadows of the sun.", 0x588, Kind::I32, QUALITY, When::Now),
    rt("rt_local_shadows", "Ray-traced local shadows", "Ray-traced shadows of local lights.", 0x58c, Kind::I32, QUALITY, When::Now),
    rt("rt_lod_light_shadows", "Ray-traced distant lights", "Ray-traced shadows of distant lights.", 0x590, Kind::Bool, SWITCH, When::Now),
    rt("rt_dynamic_shadows", "Ray-traced moving shadows", "Ray-traced shadows of moving objects.", 0x591, Kind::Bool, SWITCH, When::Now),
    rt("bvh_quality", "Ray tracing structures", "Quality of the structures the rays are traced through.", 0x4f8, Kind::I32, QUALITY, When::Now),
    quality("directional_shadow_quality", "Sun shadow quality", "Quality of the sun's shadows.", 0x4a0, Kind::I32, QUALITY, When::Reset),
    quality("global_illumination_quality", "Global illumination quality", "Quality of the global illumination.", 0x4a8, Kind::I32, QUALITY, When::Reset),
    quality("lighting_quality", "Lighting quality", "Quality of the lighting.", 0x4b4, Kind::I32, QUALITY, When::Now),
    quality("local_shadow_quality", "Local shadow quality", "Quality of the shadows of local lights.", 0x4b8, Kind::I32, QUALITY, When::Reset),
    quality("mirror_quality", "Mirror quality", "Quality of mirror reflections.", 0x4bc, Kind::I32, QUALITY, When::Reset),
    quality("particle_quality", "Particle quality", "Quality of particles.", 0x4c0, Kind::I32, QUALITY, When::Now),
    quality("reflection_quality", "Reflection quality", "Quality of reflections.", 0x4c4, Kind::I32, QUALITY, When::Reset),
    quality("subsurface_scatter_quality", "Subsurface scattering", "Quality of subsurface scattering (skin and the like).", 0x4c8, Kind::I32, QUALITY, When::Reset),
    quality("tessellation", "Tessellation", "Tessellation level.", 0x4d0, Kind::I32, QUALITY, When::Now),
    quality("volumetrics_quality", "Volumetrics quality", "Quality of volumetric effects (fog, light shafts).", 0x4d8, Kind::I32, QUALITY, When::Now),
    quality("water_quality", "Water quality", "Quality of water.", 0x4dc, Kind::I32, QUALITY, When::Now),
    quality("async_compute_enabled", "Asynchronous compute", "Lets the game run work on its second, compute queue.", 0x4f0, Kind::Bool, SWITCH, When::Now),
    quality("alpha_transmission", "Light through thin surfaces", "Quality of light through thin surfaces (leaves, cloth).", 0x4f4, Kind::I32, QUALITY, When::Now),
    quality("damage_models_enabled", "Damage models", "Damage models of vehicles and objects.", 0x4fc, Kind::Bool, SWITCH, When::Now),
    quality("decal_quality", "Decal quality", "Quality of decals.", 0x500, Kind::I32, QUALITY, When::Now),
    quality("decoration_resolution_shift", "Decoration texture shift", "Resolution of decoration textures, as a power-of-two shift down.", 0x504, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Reset),
    quality("deepsurface_quality", "Deep surface quality", "Quality of deep surfaces (snow, mud, sand that deforms).", 0x508, Kind::I32, QUALITY, When::Reset),
    quality("directional_screen_space_shadow_quality", "Sun screen-space shadows", "Quality of the sun's screen-space shadows.", 0x50c, Kind::F32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Now),
    quality("fur_display_quality", "Fur display quality", "Quality of fur.", 0x514, Kind::I32, QUALITY, When::Now),
    quality("grass_lod", "Grass detail distance", "Distance scale of grass detail.", 0x518, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    quality("hair_gpu_memory_budget", "Hair memory budget", "Memory budget of hair on the card.", 0x51c, Kind::I32, QUALITY, When::Now),
    quality("hair_simulation_quality", "Hair simulation quality", "Quality of the hair simulation.", 0x520, Kind::I32, QUALITY, When::Now),
    quality("lod_scale", "Object detail distance", "Distance scale of object detail.", 0x524, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    quality("tex_lod_scale_global", "Texture distance, all", "Texture detail distance scale, all textures.", 0x528, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    quality("tex_lod_scale_mat_high", "Texture distance, high mat.", "Texture detail distance scale, high-detail materials.", 0x52c, Kind::F32, &[c("0.0625", 0.0625), c("0.125", 0.125), c("0.1875", 0.1875), c("0.25", 0.25), c("0.375", 0.375), c("0.5", 0.5), c("1", 1.0)], When::Now),
    quality("tex_lod_scale_mat_med", "Texture distance, medium mat.", "Texture detail distance scale, medium-detail materials.", 0x530, Kind::F32, &[c("0.125", 0.125), c("0.25", 0.25), c("0.375", 0.375), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("2", 2.0)], When::Now),
    quality("tex_lod_scale_mat_low", "Texture distance, low mat.", "Texture detail distance scale, low-detail materials.", 0x534, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    quality("tex_lod_scale_buildings", "Texture distance, buildings", "Texture detail distance scale, buildings.", 0x538, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    quality("tex_lod_scale_objects", "Texture distance, objects", "Texture detail distance scale, objects.", 0x53c, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    quality("tex_lod_scale_hd", "Texture distance, HD models", "Texture detail distance scale, high-detail models.", 0x540, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    quality("tex_lod_scale_orphan_hd", "Texture distance, lone HD", "Texture detail distance scale, high-detail models without a parent.", 0x544, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    quality("tex_lod_scale_lod", "Texture distance, distant", "Texture detail distance scale, distant models.", 0x548, Kind::F32, &[c("0.5", 0.5), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("8", 8.0)], When::Now),
    quality("tex_lod_scale_slod1", "Texture distance, far 1", "Texture detail distance scale, far models, level 1.", 0x54c, Kind::F32, &[c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("6", 6.0), c("8", 8.0), c("16", 16.0)], When::Now),
    quality("tex_lod_scale_slod2", "Texture distance, far 2", "Texture detail distance scale, far models, level 2.", 0x550, Kind::F32, &[c("2", 2.0), c("4", 4.0), c("6", 6.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("32", 32.0)], When::Now),
    quality("tex_lod_scale_slod3", "Texture distance, far 3", "Texture detail distance scale, far models, level 3.", 0x554, Kind::F32, &[c("4", 4.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("24", 24.0), c("32", 32.0), c("64", 64.0)], When::Now),
    quality("tex_lod_scale_slod4", "Texture distance, far 4", "Texture detail distance scale, far models, level 4.", 0x558, Kind::F32, &[c("8", 8.0), c("16", 16.0), c("24", 24.0), c("32", 32.0), c("48", 48.0), c("64", 64.0), c("128", 128.0)], When::Now),
    quality("small_cull_threshold", "Small object cull size", "Size under which small objects are not drawn.", 0x55c, Kind::F32, &[c("0", 0.0), c("0.5", 0.5), c("1", 1.0), c("2", 2.0), c("4", 4.0)], When::Now),
    quality("max_tex_upgrades_per_frame", "Texture upgrades a frame", "Texture detail upgrades the streamer makes a frame at most.", 0x560, Kind::I32, &[c("1", 1.0), c("2", 2.0), c("5", 5.0), c("10", 10.0), c("20", 20.0), c("40", 40.0)], When::Now),
    quality("texture_streaming_quality", "Texture streaming quality", "Quality of texture streaming.", 0x564, Kind::I32, QUALITY, When::Now),
    quality("lens_flares_screen_res_div_exponent", "Lens flare resolution shift", "Resolution of lens flares, as a power-of-two division of the screen.", 0x568, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0)], When::Now),
    quality("ped_max_texture_quality", "People texture limit", "Highest texture quality of people.", 0x57c, Kind::I32, QUALITY, When::Now),
    quality("ped_prop_max_texture_quality", "People props texture limit", "Highest texture quality of people's props.", 0x580, Kind::I32, QUALITY, When::Now),
    quality("pom_quality", "Parallax occlusion quality", "Quality of parallax occlusion mapping.", 0x584, Kind::I32, QUALITY, When::Now),
    quality("shadow_alpha_shadow_quality", "See-through shadow quality", "Quality of shadows of see-through surfaces.", 0x59c, Kind::I32, QUALITY, When::Now),
    quality("shadow_alpha_tinted_shadows", "Tinted see-through shadows", "Tinted shadows of see-through surfaces.", 0x5a0, Kind::Bool, SWITCH, When::Now),
    quality("shadow_grass_shadows", "Grass shadows", "Quality of grass shadows.", 0x5a4, Kind::I32, QUALITY, When::Now),
    quality("shadow_long_shadows", "Long shadows", "Long shadows.", 0x5a8, Kind::Bool, SWITCH, When::Now),
    quality("shadow_particle_shadows", "Particle shadows", "Shadows of particles.", 0x5a9, Kind::Bool, SWITCH, When::Now),
    quality("shadow_soft_shadows", "Soft shadows", "Soft shadows.", 0x5ac, Kind::I32, QUALITY, When::Reset),
    quality("ssro_sample_count", "Screen-space samples", "Samples of the screen-space reflection and occlusion.", 0x5b8, Kind::I32, &[c("1", 1.0), c("2", 2.0), c("4", 4.0), c("8", 8.0)], When::Now),
    quality("transfer_queues_enabled", "Transfer queues", "Lets the game use its copy queues.", 0x5c4, Kind::Bool, SWITCH, When::Now),
    quality("tree_quality", "Tree quality", "Quality of trees.", 0x5c8, Kind::I32, QUALITY, When::Now),
    quality("tree_tessellation_enabled", "Tree tessellation", "Tessellation of trees.", 0x5cc, Kind::Bool, SWITCH, When::Now),
    quality("imposter_quality", "Imposter quality", "Quality of imposters (flat stand-ins for distant objects).", 0x5d0, Kind::I32, QUALITY, When::Now),
    quality("vehicle_lod_bias", "Vehicle detail bias", "Detail bias of vehicles.", 0x5d4, Kind::F32, &[c("-1", -1.0), c("-0.5", -0.5), c("0", 0.0), c("0.5", 0.5), c("1", 1.0)], When::Now),
    quality("vehicle_max_texture_quality", "Vehicle texture limit", "Highest texture quality of vehicles.", 0x5d8, Kind::I32, QUALITY, When::Now),
    quality("vehicle_hd_count", "High-detail vehicles", "Vehicles in high detail at once.", 0x5dc, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("6", 6.0), c("8", 8.0)], When::Now),
    quality("volumetrics_lighting_quality", "Volumetric lighting quality", "Quality of the lighting of volumetric effects.", 0x5e0, Kind::I32, QUALITY, When::Reset),
    quality("volumetrics_raymarch_resolution_unclamped", "Volumetric full resolution", "Ray marching of volumetric effects at an unclamped resolution.", 0x5e8, Kind::Bool, SWITCH, When::Reset),
    quality("water_lighting_quality", "Water lighting quality", "Quality of the lighting of water.", 0x5ec, Kind::I32, QUALITY, When::Reset),
    quality("water_reflection_res_x", "Water reflection width", "Width of the water reflection.", 0x5f0, Kind::I32, &[c("256", 256.0), c("512", 512.0), c("1024", 1024.0), c("2048", 2048.0)], When::Now),
    quality("water_reflection_res_y", "Water reflection height", "Height of the water reflection.", 0x5f4, Kind::I32, &[c("128", 128.0), c("256", 256.0), c("512", 512.0), c("1024", 1024.0)], When::Now),
    quality("water_reflection_ssr", "Water screen-space reflection", "Screen-space reflections on water.", 0x5f8, Kind::Bool, SWITCH, When::Now),
    quality("water_simulation_quality", "Water simulation quality", "Quality of the water simulation.", 0x604, Kind::I32, QUALITY, When::Reset),
    quality("water_surface_wave_sim_quality", "Water wave simulation", "Quality of the water surface wave simulation.", 0x608, Kind::I32, QUALITY, When::Now),
    quality("water_tessellation_quality", "Water tessellation", "Tessellation of water.", 0x60c, Kind::I32, QUALITY, When::Now),
    quality("weapon_max_texture_quality", "Weapon texture limit", "Highest texture quality of weapons.", 0x610, Kind::I32, QUALITY, When::Now),
    quality("world_height_shadow_quality", "Height-map shadow quality", "Quality of the world height-map shadows.", 0x614, Kind::F32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Now),
    quality("map_msaa", "Map multisampling", "Multisampling of the map.", 0x618, Kind::Bool, SWITCH, When::Now),
    quality("vrs_enabled", "Variable-rate shading", "Variable-rate shading.", 0x619, Kind::Bool, SWITCH, When::Now),
    quality("timecycle_quality", "Time-of-day quality", "Quality of the time-of-day effects.", 0x61c, Kind::I32, QUALITY, When::Now),
    quality("manual_mip_bias", "Texture level bias", "Texture level bias added by hand (below 0 sharper, above 0 blurrier).", 0x620, Kind::F32, &[c("-2", -2.0), c("-1", -1.0), c("-0.5", -0.5), c("0", 0.0), c("0.5", 0.5), c("1", 1.0)], When::Now),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Keys are the file's: each once, none of them retired; every option
    /// has choices, each text once, and one with a variable names it.
    #[test]
    fn keys_and_choices_are_each_once() {
        for (i, s) in SETTINGS.iter().enumerate() {
            assert!(SETTINGS[..i].iter().all(|o| o.key != s.key), "{} twice", s.key);
            assert!(!RETIRED.contains(&s.key), "{} is retired", s.key);
            assert!(!s.choices.is_empty(), "{} has no choices", s.key);
            for (k, c) in s.choices.iter().enumerate() {
                let once = s.choices[..k].iter().all(|o| !o.text.eq_ignore_ascii_case(c.text));
                assert!(once, "{}: {}", s.key, c.text);
            }
            assert!(s.env.is_none_or(|v| v.starts_with("STARROCK_")), "{}", s.key);
        }
    }

    /// The table runs page by page, in the menu's order, and every page has
    /// options.
    #[test]
    fn pages_run_in_order() {
        let order = |p: Page| Page::ALL.iter().position(|&q| q == p).unwrap();
        assert!(SETTINGS.windows(2).all(|w| order(w[0].page) <= order(w[1].page)));
        assert!(Page::ALL.iter().all(|&p| SETTINGS.iter().any(|s| s.page == p)));
    }

    /// The words the player reads name the game, not the title or the layer.
    #[test]
    fn labels_and_abouts_speak_of_the_game() {
        for s in SETTINGS {
            for text in [s.label, s.about] {
                let lower = text.to_ascii_lowercase();
                assert!(!lower.contains("title") && !lower.contains("layer"), "{}: {text}", s.key);
            }
        }
    }
}
