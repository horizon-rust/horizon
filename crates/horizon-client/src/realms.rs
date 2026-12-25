//! Minecraft Realms screens: `RealmsMainScreen` with its `RealmsHeader`, the join-code and
//! pending-invite screens, the owner's open/close, `RealmsPopups.infoPopupScreen` for the
//! questions, `GetServerDetailsTask` under `RealmsLongRunningMcoTaskScreen` for Play, and
//! `RealmsResetWorldScreen` with its template, local-world and upload screens.
//! Layout from the vanilla screens' behaviour and the game's own sprites.
//!
//! Realms is used only with the signed-in player's own Microsoft account: the session the
//! launcher hands over after its owner check (`auth::current`). Without one (offline play, an
//! expired token) the screen says so and makes no request. Every request runs on a worker
//! thread; the title polls the results once a frame (`poll`).
mod backups;
mod configure;
mod creation;
mod directory;
mod invites;
mod joining;
mod options;
mod popup;
mod transfers;
use configure::SettingsLayout;
pub mod availability;
pub mod client;
pub mod download;
mod draw_notice;
mod players_list;
pub mod upload;

use crate::hud::{HudAtlas, HudBatch, rgba};
use crate::text::Text;
use client::{
    Backup, InviteCode, PendingInviteDto, PlayerInfo, RealmAddress, RealmServer, RealmSetting,
    RealmSlot, RealmTierConfiguration, RealmTierRange, RealmWorldOptions, RealmsClient,
    RealmsError, RealmsNotification, RegionDataDto, RegionSelectionPreferenceDto, Subscription,
    WorldDownload, WorldTemplate, WorldTemplateList,
};
use horizon_client_render::auth::{self, AuthSession};
pub(crate) use players_list::{PlayerAction, PlayerColumn};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HEADER_HEIGHT: f32 = 44.0;
const CONTENT_WIDTH: f32 = 308.0;
/// `CommonLinks.REALMS_TERMS`: the Realms terms page the terms screen's link opens.
const REALMS_TERMS_URL: &str = "https://aka.ms/MinecraftRealmsTerms";
/// `RealmsPdpScreen`'s list: the row width and the text's width beside the picture.
const PDP_ROW_WIDTH: f32 = 290.0;
const PDP_TEXT_WIDTH: f32 = 182.0;

const ROW_WIDTH: f32 = 300.0;
const ROW_HEIGHT: f32 = 36.0;
/// `RealmsSelectWorldTemplateScreen`'s rows (`ObjectSelectionList`'s 46).
const TEMPLATE_ROW: f32 = 46.0;
/// `RealmsConfigureWorldScreen`'s `MenuTabBar` height (`gui/tab_header_background`).
const TAB_HEIGHT: f32 = 24.0;
/// `hud::rgba` packing (ABGR): 160 grey, vanilla's red and `RealmsPopups.COLOR_INFO`.
const GREY: u32 = 0xFFA0_A0A0;
/// `-65536` — vanilla's invalid-input and warning red.
const RED: u32 = 0xFF00_00FF;
/// `RealmsPopups.COLOR_INFO` (8226750).
const INFO: u32 = 0xFFBE_877D;

const REALMS_INVITE_CODE: crate::clipboard::FieldId = ("realms.invite_code", 0);
const REALMS_PLAYER_NAME: crate::clipboard::FieldId = ("realms.player_name", 0);
const REALMS_UPLOAD_SEARCH: crate::clipboard::FieldId = ("realms.upload_search", 0);
const REALMS_SLOT_NAME: crate::clipboard::FieldId = ("realms.slot_name", 0);
const REALMS_CREATE_NAME: crate::clipboard::FieldId = ("realms.create_name", 0);
const REALMS_CREATE_DESC: crate::clipboard::FieldId = ("realms.create_desc", 0);
const REALMS_SETTINGS_NAME: crate::clipboard::FieldId = ("realms.settings_name", 0);
const REALMS_SETTINGS_DESC: crate::clipboard::FieldId = ("realms.settings_desc", 0);

/// `RealmsSlotOptionsScreen.DIFFICULTIES` and `GAME_MODES`, in menu order (the index
/// is what the service stores).
const DIFFICULTIES: [&str; 4] = [
    "options.difficulty.peaceful",
    "options.difficulty.easy",
    "options.difficulty.normal",
    "options.difficulty.hard",
];
const GAME_MODES: [&str; 3] = [
    "selectWorld.gameMode.survival",
    "selectWorld.gameMode.creative",
    "selectWorld.gameMode.adventure",
];
const DIFFICULTY_DEFAULT: usize = 2;
const GAME_MODE_DEFAULT: usize = 0;
/// `InviteCodeExpiration`: the seven choices, the last one never expiring.
const EXPIRATIONS: [(&str, Option<i64>); 7] = [
    (
        "mco.configure.world.invite_codes.expiration.30_minutes",
        Some(30 * 60),
    ),
    (
        "mco.configure.world.invite_codes.expiration.1_hour",
        Some(60 * 60),
    ),
    (
        "mco.configure.world.invite_codes.expiration.6_hours",
        Some(6 * 60 * 60),
    ),
    (
        "mco.configure.world.invite_codes.expiration.12_hours",
        Some(12 * 60 * 60),
    ),
    (
        "mco.configure.world.invite_codes.expiration.1_day",
        Some(24 * 60 * 60),
    ),
    (
        "mco.configure.world.invite_codes.expiration.7_days",
        Some(7 * 24 * 60 * 60),
    ),
    ("mco.configure.world.invite_codes.expiration.never", None),
];

/// `CommonLinks.BUY_REALMS`.
const BUY_REALMS: &str = "https://aka.ms/BuyJavaRealms";
/// `CommonLinks.EXTEND_REALMS_LINK`.
const EXTEND_REALMS: &str = "https://aka.ms/ExtendJavaRealms";
/// `CommonLinks.REALMS_CONTENT_CREATION`.
const REALMS_CONTENT_CREATION: &str = "https://aka.ms/MinecraftRealmsContentCreator";

/// What a worker thread hands back.
type Job<T> = Arc<Mutex<Option<T>>>;

fn try_spawn<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<Job<T>> {
    let job = Arc::new(Mutex::new(None));
    let out = Arc::clone(&job);
    let started = thread::Builder::new().name("Realms".into()).spawn(move || {
        let result = work();
        if let Ok(mut slot) = out.lock() {
            *slot = Some(result);
        }
    });
    started.inspect_err(|e| log::warn!("Horizon: could not start a Realms worker: {e}"))?;
    Ok(job)
}

fn spawn<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Job<T> {
    try_spawn(work).unwrap_or_default()
}

fn spawn_request<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, RealmsError> + Send + 'static,
) -> Job<Result<T, RealmsError>> {
    request_job(try_spawn(work))
}

// Screens that block navigation until poll consumes a result need one even when
// the OS refused to start the worker.
fn request_job<T>(
    started: std::io::Result<Job<Result<T, RealmsError>>>,
) -> Job<Result<T, RealmsError>> {
    started.unwrap_or_else(|e| {
        let error = RealmsError::Connectivity(e.to_string());
        Arc::new(Mutex::new(Some(Err(error))))
    })
}

fn take<T>(job: &Job<T>) -> Option<T> {
    job.lock().ok()?.take()
}

/// `RealmsLongRunningMcoTaskScreen`'s running task: the worker's job, the title the
/// screen shows while it runs (`LongRunningTask.getTitle`, updated as the next task
/// starts), and the flag `cancel()` sets (`LongRunningTask.abortTask`, checked
/// between the steps).
#[derive(Clone, Debug)]
pub struct RunningTask {
    job: Job<Result<(), RealmsError>>,
    title: Arc<Mutex<String>>,
    abort: Arc<AtomicBool>,
}

/// `DownloadTask`: the download-info request on a worker (`DownloadTask.run`'s retry loop)
/// and the flag its cancel sets (`LongRunningTask.aborted`).
#[derive(Clone, Debug)]
pub struct DownloadTask {
    job: Job<Result<WorldDownload, RealmsError>>,
    abort: Arc<AtomicBool>,
}

/// `RestoreTask`: `RealmsClient.restoreWorld` on a worker, retried while the service says
/// to wait, and the flag its cancel sets (`LongRunningTask.aborted`).
#[derive(Clone, Debug)]
pub struct RestoreTask {
    job: Job<Result<(), RealmsError>>,
    abort: Arc<AtomicBool>,
}

/// The account Realms may use: the launcher's Microsoft session (it hands one over only for
/// an account that owns the game) while its token is good.
fn session() -> Option<Arc<AuthSession>> {
    auth::current().filter(|s| !s.expired())
}

fn client() -> Option<RealmsClient> {
    session().map(|s| RealmsClient::production(&s))
}

/// The address `/join/pc` gave, checked before it becomes `Action::Connect`: a host name,
/// IPv4 or `[IPv6]` host, then `:` and a port number. A scheme, a path, credentials or a
/// missing port are refused.
pub fn connect_address(address: &str) -> Option<String> {
    let address = address.trim();
    let (host, port, host_ok): (&str, &str, fn(u8) -> bool) =
        if let Some(rest) = address.strip_prefix('[') {
            let (host, port) = rest.split_once("]:")?;
            (host, port, |b| {
                b.is_ascii_hexdigit() || b == b':' || b == b'.'
            })
        } else {
            let (host, port) = address.rsplit_once(':')?;
            (host, port, |b| {
                b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_'
            })
        };
    if host.is_empty() || !host.bytes().all(host_ok) {
        return None;
    }
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port.parse().ok()?;
    (port != 0).then(|| address.to_owned())
}

/// The world's resource pack the player agreed to download before joining
/// (`GetServerDetailsTask.scheduleResourcePackDownload`): the next connection to `address`
/// takes it as an allowed server pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RealmsPack {
    pub address: String,
    pub id: u128,
    pub url: String,
    pub hash: String,
}

static PENDING_PACK: Mutex<Option<RealmsPack>> = Mutex::new(None);

/// The pack for the connection to `address`, if the Realms screen asked for one.
pub fn take_pending_pack(address: &str) -> Option<RealmsPack> {
    let pack = PENDING_PACK.lock().ok()?.take()?;
    (pack.address == address).then_some(pack)
}

/// `UUID.nameUUIDFromBytes`.
fn name_uuid(bytes: &[u8]) -> u128 {
    let mut h = horizon_protocol::crypto::md5(bytes);
    h[6] = (h[6] & 0x0f) | 0x30;
    h[8] = (h[8] & 0x3f) | 0x80;
    u128::from_be_bytes(h)
}

/// `GetServerDetailsTask.generatePackId`.
pub fn pack_id(server: &RealmServer) -> u128 {
    match &server.minigame_name {
        Some(minigame) => name_uuid(format!("minigame:{minigame}").as_bytes()),
        None => name_uuid(format!("realms:{}:{}", server.name, server.active_slot).as_bytes()),
    }
}

/// `CommonLinks.extendRealms`.
/// `CommonLinks.extendRealms`: the extend page with the subscription and profile, and the
/// `ref` only for the expired-Realm paths (the subscription tab passes NONE).
fn extend_link(server: &RealmServer, profile: u128, expired: bool) -> String {
    match &server.remote_subscription_id {
        None => EXTEND_REALMS.to_owned(),
        Some(sub) => {
            let base = format!("{EXTEND_REALMS}?subscriptionId={sub}&profileId={profile:032x}");
            if expired {
                let reference = if server.expired_trial {
                    "expiredTrial"
                } else {
                    "expiredRealm"
                };
                format!("{base}&ref={reference}")
            } else {
                base
            }
        }
    }
}

/// `RealmsSettingsTab`'s two `EditBox`es both call `setMaxLength(32)`: a refill
/// (`EditBox.setValue`) and typing alike keep at most 32 UTF-16 units.
const SETTINGS_FIELD_MAX_UNITS: usize = 32;

/// `RealmsSettingsTab`'s fields: the name, the description and the region preference,
/// as the player is editing them.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsDraft {
    pub name: String,
    pub description: String,
    /// `RegionSelectionPreference`'s id: [`client::AUTOMATIC_PLAYER`],
    /// [`client::AUTOMATIC_OWNER`] or [`client::MANUAL`].
    pub preference: i32,
    /// The `RealmsRegion`'s `nameId`, while `preference` is `MANUAL`.
    pub region: Option<String>,
    /// The field with the caret: the name (false) or the description (true).
    pub on_description: bool,
    /// The picked distances, once the tier configuration arrived
    /// (`RealmsSettingsTab`'s two `OptionInstance`s; none while it hasn't).
    pub render_distance: Option<i32>,
    pub simulation_distance: Option<i32>,
}

impl SettingsDraft {
    /// The draft the tab opens with (`RealmsSettingsTab.updateData`): a Realm without a
    /// preference has `RegionSelectionPreferenceDto.DEFAULT`, automatic by owner.
    fn of(server: &RealmServer) -> Self {
        let (preference, region) = server.region_selection_preference.as_ref().map_or(
            (client::AUTOMATIC_OWNER, None),
            |p| {
                (
                    p.region_selection_preference,
                    p.preferred_region.clone().filter(|r| !r.is_empty()),
                )
            },
        );
        // `EditBox.setValue` on refill keeps at most the box's 32 UTF-16
        // units, so a longer server name or description opens truncated
        // and saves truncated, exactly as the fields hold it while editing.
        Self {
            name: horizon_client_render::ui::utf16_prefix(&server.name, SETTINGS_FIELD_MAX_UNITS),
            description: horizon_client_render::ui::utf16_prefix(
                &server.motd,
                SETTINGS_FIELD_MAX_UNITS,
            ),
            preference,
            region,
            on_description: false,
            render_distance: None,
            simulation_distance: None,
        }
    }
    /// The preference as `RegionSelectionPreferenceDto`: the region only for `MANUAL`.
    fn preference_dto(&self) -> RegionSelectionPreferenceDto {
        RegionSelectionPreferenceDto {
            region_selection_preference: self.preference,
            preferred_region: self
                .region
                .clone()
                .filter(|_| self.preference == client::MANUAL),
        }
    }
}

/// `RealmsSettingsTab.save`'s `updatedRenderDistance`/`updatedSimulationDistance`: a distance
/// is sent only when the player changed it and the tier answer lets the service configure it.
fn changed_distance(picked: Option<i32>, range: Option<&RealmTierRange>) -> Option<i32> {
    picked.filter(|picked| range.is_some_and(|range| *picked != range.current_or_default()))
}

/// `RealmsServer.shouldPlayButtonBeActive`: open and unexpired, and this client can play
/// it — the compatibility says compatible or an upgrade, or the player owns the Realm.
fn can_play(server: &RealmServer, me: Option<u128>) -> bool {
    server.is_open()
        && (server.compatibility == "COMPATIBLE"
            || server.compatibility == "NEEDS_UPGRADE"
            || me.is_some_and(|me| server.owned_by(me)))
}

/// `RealmsServer.McoServerComparator` through `RealmsServerList.updateServersList`:
/// uninitialized Realms first, then expired trials, then the player's own Realm, then
/// unexpired before expired, open before closed, and finally the id. (Snapshot realms are
/// not modelled: 26.3 release never lists them.)
fn sort_servers(servers: &mut [RealmServer], owner: Option<&str>) {
    servers.sort_by(|a, b| {
        (b.state == "UNINITIALIZED")
            .cmp(&(a.state == "UNINITIALIZED"))
            .then(b.expired_trial.cmp(&a.expired_trial))
            .then((b.owner.as_deref() == owner).cmp(&(a.owner.as_deref() == owner)))
            .then(a.expired.cmp(&b.expired))
            .then((b.state == "OPEN").cmp(&(a.state == "OPEN")))
            .then(a.id.cmp(&b.id))
    });
}

/// `RealmsSettingsTab.getTranslatableFromPreference`: a manual choice shows its region,
/// the automatic ones their own name.
fn preference_label(preference: i32, region: Option<&str>) -> String {
    let t = crate::lang::get;
    match (preference, region) {
        (client::MANUAL, Some(region)) => {
            client::region_translation_key(region).map_or_else(|| region.to_owned(), t)
        }
        (client::AUTOMATIC_PLAYER, _) => {
            t("realms.configuration.region_preference.automatic_player")
        }
        _ => t("realms.configuration.region_preference.automatic_owner"),
    }
}

/// `RealmsPreferredRegionSelectionScreen.RegionSelectionList`'s rows: automatic by player,
/// automatic by owner, then every region as a manual choice.
fn region_rows(regions: &[RegionDataDto]) -> Vec<(i32, Option<String>)> {
    [
        (client::AUTOMATIC_PLAYER, None),
        (client::AUTOMATIC_OWNER, None),
    ]
    .into_iter()
    .chain(
        regions
            .iter()
            .map(|r| (client::MANUAL, Some(r.region.clone()))),
    )
    .collect()
}

/// `RealmsConfigureWorldScreen`'s tabs, in `MenuTabBar` order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigureTab {
    Worlds,
    Players,
    Subscription,
    Settings,
}

impl ConfigureTab {
    /// The tabs in `MenuTabBar` order, which is also their index.
    const ALL: [Self; 4] = [
        Self::Worlds,
        Self::Players,
        Self::Subscription,
        Self::Settings,
    ];
    /// `RealmsWorldsTab.TITLE` and the other tabs' own titles.
    fn title(self) -> &'static str {
        match self {
            Self::Worlds => "mco.configure.worlds.title",
            Self::Players => "mco.configure.world.players.title",
            Self::Subscription => "mco.configure.world.subscription.tab",
            Self::Settings => "mco.configure.world.settings.title",
        }
    }
    /// `RealmsConfigureWorldScreen.init`'s `setTabActiveState(3, !serverData.expired)`: an
    /// expired Realm's settings tab is off (with the expired tooltip).
    fn enabled(self, expired: bool) -> bool {
        self != Self::Settings || !expired
    }
}

/// The tab bar's geometry over `MenuTabBar.builder(this, width)`: the bar is at most 400
/// wide, centred, and each of the four tabs is an eighth of its inner width rounded up to an
/// even number (`Java`'s integer division before the rounding).
fn tab_geometry(w: f32) -> (f32, f32) {
    let width = w.min(400.0) - 28.0;
    let x = (((w - width) / 2.0).floor() / 2.0).ceil() * 2.0;
    let tab = ((width / 4.0).floor() / 2.0).ceil() * 2.0;
    (x, tab)
}

/// `RealmsSettingsTab`'s column: its `GridLayout` gives every cell `padding(8)`
/// (`defaultCellSetting().padding(8)`), and each `CommonLayouts.labeledElement` is a
/// 9-tall label, 4 of spacing, then its 20-tall widget. The region cell's widget is the
/// 9-tall preference line over the 20-tall button; the toggle cell is the button alone.
const SETTINGS_CELL_PADDING: f32 = 8.0;
const SETTINGS_LABEL_HEIGHT: f32 = 9.0;
const SETTINGS_LABEL_SPACING: f32 = 4.0;
const SETTINGS_WIDGET_HEIGHT: f32 = 20.0;
/// A plain `labeledElement` cell: (9 + 4 + 20) + padding top and bottom.
const SETTINGS_ROW_HEIGHT: f32 = SETTINGS_LABEL_HEIGHT
    + SETTINGS_LABEL_SPACING
    + SETTINGS_WIDGET_HEIGHT
    + 2.0 * SETTINGS_CELL_PADDING;
/// The region cell: (label 9 + spacing 4 + line 9 + button 20) + padding.
const SETTINGS_REGION_ROW_HEIGHT: f32 = SETTINGS_LABEL_HEIGHT
    + SETTINGS_LABEL_SPACING
    + SETTINGS_LABEL_HEIGHT
    + SETTINGS_WIDGET_HEIGHT
    + 2.0 * SETTINGS_CELL_PADDING;

/// `RealmsSettingsTab`'s row tops relative to the column's own top — name, description,
/// render distance, simulation distance, region, toggle — and the column's height. The
/// two distance rows exist only once the tier answer is there (`createDistanceOption`).
fn settings_rows(with_tier: bool) -> ([f32; 6], f32) {
    let mut rows = [0.0; 6];
    rows[1] = SETTINGS_ROW_HEIGHT;
    if with_tier {
        rows[2] = 2.0 * SETTINGS_ROW_HEIGHT;
        rows[3] = 3.0 * SETTINGS_ROW_HEIGHT;
        rows[4] = 4.0 * SETTINGS_ROW_HEIGHT;
        rows[5] = rows[4] + SETTINGS_REGION_ROW_HEIGHT;
    } else {
        rows[4] = 2.0 * SETTINGS_ROW_HEIGHT;
        rows[5] = rows[4] + SETTINGS_REGION_ROW_HEIGHT;
    }
    (
        rows,
        rows[5] + SETTINGS_WIDGET_HEIGHT + 2.0 * SETTINGS_CELL_PADDING,
    )
}

/// `GridLayoutTab.doLayout`'s `FrameLayout.alignInRectangle(..., 0.5F, 1/6F)` inside the
/// tab area below the 24-tall `MenuTabBar` and above the 33-tall footer. Java's `int`
/// cast truncates toward zero, which matters on short windows.
fn settings_column_top(h: f32, content_height: f32) -> f32 {
    24.0 + ((h - 24.0 - 33.0 - content_height) / 6.0).trunc()
}

/// `StringUtil.isBlank`: Java whitespace plus nonbreaking spaces, but not U+0085.
fn is_blank(text: &str) -> bool {
    text.chars()
        .all(|c| (c.is_whitespace() && c != '\u{85}') || ('\u{1c}'..='\u{1f}').contains(&c))
}

fn player_uuid(player: &PlayerInfo) -> Option<u128> {
    player
        .uuid
        .as_deref()
        .and_then(auth::parse_uuid)
        .filter(|&id| id != 0)
}

/// A configuration screen with no data yet, for an error screen's `nextScreen`
/// (`RealmsConfigureWorldScreen.createErrorScreen` returns the list or the tab it came
/// from); the fetch starters run when it is restored.
fn configure_screen(server: RealmServer, tab: ConfigureTab) -> SubScreen {
    SubScreen::Configure {
        server,
        tab,
        subscription: None,
        subscription_job: None,
        detail: None,
        detail_job: None,
        deleting: None,
        switching_slot: None,
        member_job: None,
        settings: None,
        players_scroll: crate::ui::Scroll::default(),
        tier: None,
        tier_job: None,
        regions: None,
        regions_job: None,
        saving: None,
        error: None,
        job: None,
    }
}

/// `RealmsSettingsTab.isRealmNameValid`: a name that trims to something and has no
/// leading or trailing whitespace.
fn realm_name_valid(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty() && name.len() == trimmed.len()
}

/// `RealmsWorldOptions.getSlotName`: the player's own name, else the empty marker, else
/// "World N" by the slot's number.
fn slot_name(options: &RealmWorldOptions, slot: i32) -> String {
    if !options.slot_name.trim().is_empty() {
        return options.slot_name.clone();
    }
    if options.empty {
        return crate::lang::get("mco.configure.world.slot.empty");
    }
    crate::lang::tr("mco.configure.world.slot", &[&slot])
}

/// `WorldSelectionList.filterAccepts`: the level name or its folder contains the filter,
/// case-insensitively (`String.toLowerCase(Locale.ROOT)`).
fn upload_matches(world: &crate::title::WorldEntry, query: &str) -> bool {
    let query = query.to_lowercase();
    query.is_empty()
        || world.name.to_lowercase().contains(&query)
        || world.folder.to_lowercase().contains(&query)
}

/// `RealmsTextureManager.getTexture`: the base64 PNG decoded and resampled to the 64x64
/// `horizon/world-iconN` slot (nearest texel, like `skins::resample_64`).
fn template_image(encoded: &str) -> Option<Vec<u8>> {
    let bytes = crate::skins::base64_decode(encoded)?;
    let (width, height, rgba) = crate::hud::decode_image_bytes(&bytes).ok()?;
    resample_icon(width, height, &rgba)
}

/// A cheap identity for a base64 picture, so two images of the same length never share
/// a cache entry.
fn encoded_key(encoded: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    encoded.hash(&mut hasher);
    hasher.finish()
}

/// `RealmsWorldSlotButton.State`'s picture, in `extractContents`' order: a minigame's
/// image (or `presets/isles.png` when it has none), the empty frame, a template's own
/// image, or the slot's title panorama.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotPicture<'a> {
    Image(&'a str),
    Preset,
    Empty,
    Panorama(&'static str),
}

/// `RealmsWorldSlotButton.State`: `image` is the minigame's `minigameImage` for slot 4
/// and the slot's `templateImage` otherwise (only when its `templateId` is not -1).
fn slot_picture(slot: i32, empty: bool, image: Option<&str>) -> SlotPicture<'_> {
    if slot == 4 {
        return image.map_or(SlotPicture::Preset, SlotPicture::Image);
    }
    if empty {
        return SlotPicture::Empty;
    }
    if let Some(image) = image {
        return SlotPicture::Image(image);
    }
    match slot {
        1 => SlotPicture::Panorama("panorama_0"),
        2 => SlotPicture::Panorama("panorama_2"),
        3 => SlotPicture::Panorama("panorama_3"),
        _ => SlotPicture::Empty,
    }
}

/// `TextRenderingUtils.decompose(I18n.get("mco.template.select.none", "%link"), link)`:
/// the translated message's lines, the one holding the `%s` argument split into
/// `before`/`link`/`after`; every other line is whole (`link` is None).
fn template_none_lines(text: &str, link: &str) -> Vec<(String, Option<String>, String)> {
    text.replacen("%s", "%link", 1)
        .split('\n')
        .map(|line| match line.split_once("%link") {
            Some((before, after)) => (before.to_owned(), Some(link.to_owned()), after.to_owned()),
            None => (line.to_owned(), None, String::new()),
        })
        .collect()
}

fn resample_icon(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }
    let mut out = vec![0u8; 64 * 64 * 4];
    for y in 0..64 {
        for x in 0..64 {
            let (sx, sy) = (x * w / 64, y * h / 64);
            let source = (sy * w + sx) * 4;
            let target = (y * 64 + x) * 4;
            out[target..target + 4].copy_from_slice(&rgba[source..source + 4]);
        }
    }
    Some(out)
}

/// `PlayerFaceExtractor`/`RealmsUtil.extractPlayerFace`: the head's front 8x8 texels at
/// (8, 8) with the hat layer (40, 8) over them, scaled to the 64x64 slot.
fn face_from_skin(skin: &[u8]) -> Option<Vec<u8>> {
    if skin.len() < 64 * 64 * 4 {
        return None;
    }
    let mut out = vec![0u8; 64 * 64 * 4];
    for y in 0..8 {
        for x in 0..8 {
            let base = ((8 + y) * 64 + 8 + x) * 4;
            let hat = ((8 + y) * 64 + 40 + x) * 4;
            let mut texel = [skin[base], skin[base + 1], skin[base + 2], skin[base + 3]];
            let hat_alpha = skin[hat + 3] as u16;
            if hat_alpha > 0 {
                for channel in 0..3 {
                    texel[channel] = ((skin[hat + channel] as u16 * hat_alpha
                        + texel[channel] as u16 * (255 - hat_alpha))
                        / 255) as u8;
                }
                texel[3] = 255;
            }
            for dy in 0..8 {
                for dx in 0..8 {
                    let target = ((y * 8 + dy) * 64 + x * 8 + dx) * 4;
                    out[target..target + 4].copy_from_slice(&texel);
                }
            }
        }
    }
    Some(out)
}

/// Upload a decoded 64x64 picture into a `horizon/world-iconN` atlas slot (the slots the
/// title world list uses) and name its sprite. `None` when the atlas has no such slot.
fn icon_sprite(batch: &mut HudBatch, atlas: &HudAtlas, slot: usize, rgba: &[u8]) -> Option<String> {
    let sprite = format!("horizon/world-icon{}", slot % crate::hud::WORLD_ICON_SLOTS);
    let rect = atlas.sprites.get(&sprite)?;
    batch.patches.push(crate::font::Patch {
        x: (rect.u0 * atlas.width as f32).round() as u32,
        y: (rect.v0 * atlas.height as f32).round() as u32,
        width: 64,
        height: 64,
        rgba: rgba.to_vec(),
    });
    Some(sprite)
}

/// `InviteCodeExpiration.closestTo`: the choice nearest the time left on the code.
fn closest_expiration(expiration_millis: i64) -> usize {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let left = (expiration_millis - now).max(0) / 1000;
    let mut best = EXPIRATIONS.len() - 1;
    let mut best_delta = i64::MAX;
    for (i, (_, seconds)) in EXPIRATIONS.iter().enumerate() {
        let Some(seconds) = seconds else { continue };
        let delta = (left - seconds).abs();
        if delta < best_delta {
            best_delta = delta;
            best = i;
        }
    }
    best
}

/// `RealmsSubscriptionTab.daysLeftPresentation`: what the days-left line says, in the
/// caller's language; empty when nothing is left to say.
fn days_left_text(days_left: i32, expired: bool) -> String {
    let t = crate::lang::get;
    if days_left < 0 && expired {
        return t("mco.configure.world.subscription.expired");
    }
    if days_left <= 1 {
        return t("mco.configure.world.subscription.less_than_a_day");
    }
    let (months, days) = (days_left / 30, days_left % 30);
    match (months > 0, days > 0) {
        (true, true) => crate::lang::tr(
            "mco.configure.world.subscription.remaining.months.days",
            &[&months, &days],
        ),
        (true, false) => crate::lang::tr(
            "mco.configure.world.subscription.remaining.months",
            &[&months],
        ),
        (false, true) => {
            crate::lang::tr("mco.configure.world.subscription.remaining.days", &[&days])
        }
        (false, false) => String::new(),
    }
}

/// `RealmsUtil.convertToAgePresentationFromInstant`: "now", seconds, minutes, hours or days
/// ago, from an epoch-millisecond stamp. The clock is the wall clock, not the animation
/// clock `hud_overlays::now_ms` (that one counts from the process start).
fn age_presentation(epoch_millis: i64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let diff = now - epoch_millis;
    if diff < 0 {
        return crate::lang::get("mco.time.now");
    }
    let seconds = diff / 1000;
    let key = if seconds < 60 {
        ("mco.time.secondsAgo", seconds)
    } else if seconds < 3600 {
        ("mco.time.minutesAgo", seconds / 60)
    } else if seconds < 86400 {
        ("mco.time.hoursAgo", seconds / 3600)
    } else {
        ("mco.time.daysAgo", seconds / 86400)
    };
    crate::lang::tr(key.0, &[&key.1 as &dyn std::fmt::Display])
}

/// `RealmsBackupScreen.Entry.populateChangeList`: each backup's metadata keys that differ
/// from the older backup (or are missing there); the last backup has none. An `uploaded`
/// key's value is the backup's short date.
fn backup_changes(backups: &[Backup]) -> Vec<std::collections::HashMap<String, String>> {
    let mut out = Vec::with_capacity(backups.len());
    for (index, backup) in backups.iter().enumerate() {
        let mut changes = std::collections::HashMap::new();
        if index + 1 < backups.len() {
            let older = &backups[index + 1];
            for (key, value) in &backup.metadata {
                if let Some(old) = older.metadata.get(key)
                    && !key.contains("uploaded")
                    && old == value
                {
                    continue;
                }
                if key.contains("uploaded") {
                    changes.insert(key.clone(), short_date_text(backup.last_modified));
                } else {
                    changes.insert(key.clone(), value.clone());
                }
            }
        }
        out.push(changes);
    }
    out
}

/// `RealmsBackupInfoScreen.BackupInfoListEntry.translateKey`.
fn backup_info_key(key: &str) -> String {
    let t = crate::lang::get;
    let candidate = match key {
        "template_name" => "mco.backup.entry.templateName",
        "game_difficulty" => "mco.backup.entry.gameDifficulty",
        "name" => "mco.backup.entry.name",
        "game_server_version" => "mco.backup.entry.gameServerVersion",
        "uploaded" => "mco.backup.entry.uploaded",
        "enabled_packs" => "mco.backup.entry.enabledPack",
        "description" => "mco.backup.entry.description",
        "game_mode" => "mco.backup.entry.gameMode",
        "seed" => "mco.backup.entry.seed",
        "world_type" => "mco.backup.entry.worldType",
        _ => "mco.backup.entry.undefined",
    };
    t(candidate)
}

/// `RealmsBackupInfoScreen.checkForSpecificMetadata`: game modes and difficulties by the
/// index the service stored, world types by their name; everything else literal.
fn backup_info_value(key: &str, value: &str) -> String {
    let t = crate::lang::get;
    let lower = key.to_lowercase();
    if lower.contains("game") && lower.contains("mode") {
        return value
            .parse::<usize>()
            .ok()
            .and_then(|index| GAME_MODES.get(index))
            .map(|key| t(key))
            .unwrap_or_else(|| t("mco.backup.unknown"));
    }
    if lower.contains("game") && lower.contains("difficulty") {
        return value
            .parse::<usize>()
            .ok()
            .and_then(|index| DIFFICULTIES.get(index))
            .map(|key| t(key))
            .unwrap_or_else(|| t("mco.backup.unknown"));
    }
    if key == "world_type" {
        let name = match value.to_uppercase().as_str() {
            "NORMAL" => "normal",
            "MINIGAME" => "minigame",
            "ADVENTUREMAP" => "adventureMap",
            "EXPERIENCE" => "experience",
            "INSPIRATION" => "inspiration",
            _ => return t("mco.backup.entry.worldType.unknown"),
        };
        return t(&format!("mco.backup.entry.worldType.{name}"));
    }
    value.to_owned()
}

/// `RealmsSubscriptionTab.localPresentation`: the start date in the player's own local
/// time. The process has no locale to format with, so the shape is fixed (`%Y-%m-%d`)
/// where vanilla asks for the locale's medium date.
/// `Util.localizedDateFormatter(FormatStyle.MEDIUM)` — `DateTimeFormatter
/// .ofLocalizedDateTime`: each locale's medium date-time shape. The port has no
/// locale database, so the language's shape comes from this table (zh's medium
/// date-time is `2026年11月6日 12:16:04`), with an ISO fallback.
fn start_date_text(epoch_millis: i64) -> String {
    let Some(time) = chrono::DateTime::from_timestamp_millis(epoch_millis) else {
        return String::new();
    };
    let time = time.with_timezone(&chrono::Local);
    let format = match crate::lang::code().as_str() {
        "zh_cn" | "zh_tw" | "lzh" => "%Y年%-m月%-d日 %H:%M:%S",
        "ja_jp" => "%Y/%-m/%-d %H:%M:%S",
        _ => "%Y-%m-%d %H:%M:%S",
    };
    time.format(format).to_string()
}

/// `RealmsEditInviteCodeScreen.DATE_FORMAT`: `Util.localizedDateFormatter(SHORT)`. The
/// port has no locale database, so each language's short shape is spelled out with an
/// ISO fallback (vanilla itself formats per locale).
fn short_date_text(epoch_millis: i64) -> String {
    let Some(time) = chrono::DateTime::from_timestamp_millis(epoch_millis) else {
        return String::new();
    };
    let time = time.with_timezone(&chrono::Local);
    let format = match crate::lang::code().as_str() {
        "zh_cn" | "zh_tw" | "lzh" | "ja_jp" => "%Y/%-m/%-d %H:%M",
        "en_us" => "%-m/%-d/%y %-I:%M %p",
        _ => "%Y-%m-%d %H:%M",
    };
    time.format(format).to_string()
}

/// One 200-wide column line of the subscription tab.
fn subscription_label(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    x: f32,
    y: f32,
    text: &str,
    color: u32,
) {
    batch.text(atlas, text, x, y, color, true);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayoutState {
    Loading,
    NoRealms,
    List,
}

#[derive(Clone, Debug)]
pub enum FetchState {
    /// No Microsoft session: nothing is asked of the service.
    Unauthenticated,
    Loading(Job<Result<Vec<RealmServer>, RealmsError>>),
    Loaded(Vec<RealmServer>),
    Error(RealmsError),
}

/// A `RealmsPopups.infoPopupScreen`: Continue or Cancel.
#[derive(Clone, Debug)]
pub enum Popup {
    /// `RealmsMainScreen.leaveClicked`.
    Leave(RealmServer),
    /// `GetServerDetailsTask.resourcePackDownloadConfirmationScreen`.
    ResourcePack { pack: RealmsPack },
    /// `RealmsSubscriptionTab`'s delete question (only offered once the Realm has expired).
    Delete(RealmServer),
    /// `RealmsPlayersTab.PlayerEntry.uninvite`'s confirm (`RealmsConfirmScreen`).
    Uninvite {
        player: PlayerInfo,
        parent: Box<SubScreen>,
    },
    /// `RealmsWorldsTab.switchToFullSlot`'s question, then `RealmsClient.switchSlot`.
    SwitchSlot { server: RealmServer, slot: i32 },
    /// `RealmsWorldsTab.switchToEmptySlot`'s question — the same text as the full slot's —
    /// then `RealmsResetWorldScreen.forEmptySlot`.
    SwitchEmpty { server: RealmServer, slot: i32 },
    /// `RealmsBackupScreen.Entry.restoreClicked`: the warning popup over the backup list,
    /// then `RealmsClient.restoreWorld`.
    RestoreBackup {
        server: RealmServer,
        slot_id: i32,
        backup: Backup,
        /// The list as it was, so the popup can draw it behind (the background screen).
        list: Vec<Backup>,
        selected: Option<usize>,
    },
    /// `RealmsBackupScreen.downloadClicked`: the info popup over the backup list, then
    /// `DownloadTask`.
    DownloadLatest {
        server: RealmServer,
        slot_id: i32,
        /// The list as it was, so the popup can draw it behind (the background screen).
        list: Vec<Backup>,
        selected: Option<usize>,
    },
    /// `checkDownloadSize`'s `warningAcknowledgePopupScreen`: the world is over 5 GiB, OK
    /// starts the download anyway (Escape leaves the download screen idle, as vanilla's
    /// `checked` flag does).
    DownloadOversized {
        server: RealmServer,
        slot_id: i32,
        download: WorldDownload,
        world_name: String,
        /// The download screen under the popup, so its dots keep blinking.
        started: Instant,
    },
    /// `RealmsSettingsTab`'s close question (`RealmsPopups.customPopupScreen` over the
    /// configuration screen): Continue saves and closes, Cancel returns to the tab.
    CloseWorld {
        server: RealmServer,
        settings: SettingsDraft,
        detail: Option<Result<RealmServer, RealmsError>>,
        tier: Option<Result<RealmTierConfiguration, RealmsError>>,
    },
    /// `ConfirmLinkScreen.confirmLink`: a website the screen would open, asked first. The
    /// parent is the screen the answer returns to (`ConfirmLinkScreen`'s `parentScreen`).
    OpenLink {
        url: String,
        parent: Box<SubScreen>,
        /// Where a yes goes; the popup itself when its URL button asked.
        open_parent: Option<Box<SubScreen>>,
    },
    /// `RealmsNotification.InfoPopup.buildScreen`: a `PopupScreen` over the list.
    Notice {
        uuid: String,
        title: String,
        message: String,
        image: Option<String>,
        url: Option<(String, String)>,
    },
}

/// `RealmsResetWorldScreen`'s entry points (`forResetSlot`, `forEmptySlot`, `forNewRealm`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetKind {
    /// `forResetSlot`: the world is replaced after a warning; the active slot's.
    Reset,
    /// `forEmptySlot`: the slot has no world yet.
    Empty,
    /// `forNewRealm`: the Realm itself does not exist yet; the reset creates it first
    /// (`RealmCreationTask`).
    NewRealm,
}

impl ResetKind {
    /// The screen's title (`RealmsResetWorldScreen`'s constants).
    fn title(self) -> &'static str {
        match self {
            Self::Reset => "mco.reset.world.title",
            Self::Empty => "mco.configure.world.switch.slot",
            Self::NewRealm => "mco.selectServer.create",
        }
    }
    /// The subtitle, and whether it is the red warning.
    fn subtitle(self) -> (&'static str, bool) {
        match self {
            Self::Reset => ("mco.reset.world.warning", true),
            Self::Empty => ("mco.configure.world.switch.slot.subtitle", false),
            Self::NewRealm => ("mco.selectServer.create.subtitle", false),
        }
    }
    /// `RESET_WORLD_RESET_TASK_TITLE` and `CREATE_WORLD_RESET_TASK_TITLE`.
    fn task_title(self) -> &'static str {
        match self {
            Self::Reset => "mco.reset.world.resetting.screen.title",
            Self::Empty | Self::NewRealm => "mco.create.world.reset.title",
        }
    }
}

/// The four template groups of `RealmsResetWorldScreen`'s grid, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateGroup {
    Normal,
    Adventure,
    Experience,
    Inspiration,
}

/// `RealmsCreateWorldFlow.createWorld`'s target: the reset screen's Generate New World
/// tile asks the title for the Create New World screen, whose settings upload into
/// `slot`.
#[derive(Clone, Debug)]
pub struct CreateWorldRequest {
    pub server: RealmServer,
    pub slot: i32,
    pub kind: ResetKind,
    /// `RealmCreationTask`'s name and description, for `ResetKind::NewRealm`.
    pub creation: Option<(String, String)>,
}

include!("realms/preset_world.rs");

impl TemplateGroup {
    const ALL: [Self; 4] = [
        Self::Normal,
        Self::Adventure,
        Self::Experience,
        Self::Inspiration,
    ];

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|g| *g == self)
            .expect("a group is in ALL")
    }
    /// `RealmsServer.WorldType`'s name: what `fetchWorldTemplates` puts in the path.
    fn world_type(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Adventure => "ADVENTUREMAP",
            Self::Experience => "EXPERIENCE",
            Self::Inspiration => "INSPIRATION",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Normal => "mco.reset.world.template",
            Self::Adventure => "mco.reset.world.adventure",
            Self::Experience => "mco.reset.world.experience",
            Self::Inspiration => "mco.reset.world.inspiration",
        }
    }
}

/// `RealmsSelectWorldTemplateScreen`'s list: one page fetched on a worker, the number of
/// the page after it, and whether it was the last (the list shows each page as it lands).
type TemplatePages = Job<Result<(Vec<WorldTemplate>, i32, bool), RealmsError>>;

#[derive(Clone, Debug)]
pub enum SubScreen {
    Main,
    JoinCode {
        code: String,
        error: Option<String>,
        job: Option<Job<Result<(), RealmsError>>>,
    },
    PendingInvites {
        invites: Option<Result<Vec<PendingInviteDto>, RealmsError>>,
        job: Option<Job<Result<Vec<PendingInviteDto>, RealmsError>>>,
        /// The list's scroll (`ObjectSelectionList`): the port drew what fit before.
        scroll: crate::ui::Scroll,
        /// The clicked row (`ContainerObjectSelectionList`'s selection).
        selected: Option<usize>,
    },
    /// `RealmsBackupScreen`: the Realm's automatic backups.
    Backups {
        server: RealmServer,
        slot_id: i32,
        backups: Option<Result<Vec<Backup>, RealmsError>>,
        list_job: Option<Job<Result<Vec<Backup>, RealmsError>>>,
        /// `RestoreTask` while the restore runs.
        restore_job: Option<RestoreTask>,
        /// `DownloadTask` while it asks the service for the latest world's links.
        download_task: Option<DownloadTask>,
        /// The clicked row (`ContainerObjectSelectionList`'s selection).
        selected: Option<usize>,
        /// The list's scroll (`ContainerObjectSelectionList`).
        scroll: crate::ui::Scroll,
    },
    /// `RealmsDownloadLatestWorldScreen`: the latest world's archive coming down into the
    /// saves folder, with vanilla's bar, percentage, speed and Cancel.
    DownloadLatest {
        server: RealmServer,
        slot_id: i32,
        /// `WorldDownload`: where the world and its resource pack come from.
        download: WorldDownload,
        /// `downloadName`: the name the unpacked world takes (before `FileDownload`'s
        /// clean-up).
        world_name: String,
        /// `checkDownloadSize`'s HEAD: the link's `Content-Length`, run once.
        size_job: Option<Job<u64>>,
        progress: Arc<download::DownloadProgress>,
        job: Option<Job<Result<(), download::DownloadError>>>,
        error: Option<download::DownloadError>,
        /// The worker answered (done or failed): Cancel gives way to Done.
        done: bool,
        /// When the screen opened: the dots' blink (`tickCount / 10` at 20 ticks a second).
        started: Instant,
        /// `previousWrittenBytes`/`previousTimeSnapshot`/`bytesPersSecond`: the written
        /// bytes, when they were sampled, and the last rate, sampled every 20 ticks.
        speed: std::cell::Cell<(u64, Instant, u64)>,
    },
    /// `RealmsBackupInfoScreen`: one backup's changed metadata.
    BackupInfo {
        server: RealmServer,
        slot_id: i32,
        backup: Backup,
        /// The list it came from, so Back returns to it as it was (`lastScreen`).
        list: Vec<Backup>,
        selected: Option<usize>,
        list_scroll: crate::ui::Scroll,
        scroll: crate::ui::Scroll,
    },
    Configure {
        server: RealmServer,
        tab: ConfigureTab,
        /// `RealmsClient.subscriptionFor` on a worker, then its answer (the subscription tab).
        subscription: Option<Result<Subscription, RealmsError>>,
        subscription_job: Option<Job<Result<Subscription, RealmsError>>>,
        /// `RealmsClient.getOwnRealm` on a worker, then its answer (the slots and players).
        detail: Option<Result<RealmServer, RealmsError>>,
        detail_job: Option<Job<Result<RealmServer, RealmsError>>>,
        /// `RealmsClient.deleteRealm` on a worker, from the subscription tab's question.
        deleting: Option<Job<Result<(), RealmsError>>>,
        /// `RealmsClient.switchSlot` from the Worlds tab's question.
        switching_slot: Option<Job<Result<(), RealmsError>>>,
        /// `RealmsClient.op`/`deop` returns the complete operator roster.
        member_job: Option<Job<Result<client::Ops, RealmsError>>>,
        /// The settings tab's editable fields, once the tab has been opened.
        settings: Option<SettingsDraft>,
        /// The players tab's list scroll (`InvitedObjectSelectionList`).
        players_scroll: crate::ui::Scroll,
        /// `RealmsClient.getRealmTierConfiguration`, then its answer: the settings tab's
        /// distance sliders (`tierConfigurationFetched` keeps it to one fetch).
        tier: Option<Result<RealmTierConfiguration, RealmsError>>,
        tier_job: Option<Job<Result<RealmTierConfiguration, RealmsError>>>,
        /// `RealmsClient.preferredRegions` for the region preference screen.
        regions: Option<Result<Vec<RegionDataDto>, RealmsError>>,
        regions_job: Option<Job<Result<Vec<RegionDataDto>, RealmsError>>>,
        /// `RealmsClient.updateConfiguration` on a worker.
        saving: Option<Job<Result<(), RealmsError>>>,
        error: Option<String>,
        /// `RealmsClient.open`/`close` on a worker.
        job: Option<Job<Result<(), RealmsError>>>,
    },
    /// `RealmsSlotOptionsScreen`: the active slot's name and world options.
    SlotOptions {
        server: RealmServer,
        slot: RealmSlot,
        name: String,
        difficulty: usize,
        game_mode: usize,
        force_game_mode: bool,
        spawn_protection: i32,
        /// `RealmsClient.updateSlot` on a worker.
        job: Option<Job<Result<(), RealmsError>>>,
        error: Option<String>,
    },
    /// `RealmsPreferredRegionSelectionScreen`: the region preference list.
    RegionPreference {
        server: RealmServer,
        /// The settings tab's draft, which Done writes the choice back to.
        settings: SettingsDraft,
        regions: Vec<RegionDataDto>,
        /// The highlighted row: `(preference, region)`.
        selected: Option<(i32, Option<String>)>,
        /// The list's scroll (`ObjectSelectionList`): the rows can outgrow the screen.
        scroll: crate::ui::Scroll,
        /// The settings tab's data, carried back so its save can run at once.
        detail: Option<Result<RealmServer, RealmsError>>,
        tier: Option<Result<RealmTierConfiguration, RealmsError>>,
    },
    /// `RealmsInviteCodesScreen`: the Realm's shareable codes.
    InviteCodes {
        server: RealmServer,
        codes: Option<Result<Vec<InviteCode>, RealmsError>>,
        list_job: Option<Job<Result<Vec<InviteCode>, RealmsError>>>,
        /// `createInviteCode` on a worker.
        job: Option<Job<Result<(), RealmsError>>>,
        error: Option<String>,
        /// The highlighted row (`InviteCodeSelectionList`).
        selected: Option<usize>,
    },
    /// `RealmsEditInviteCodeScreen`: one code's active flag and expiration.
    EditCode {
        server: RealmServer,
        code: InviteCode,
        active: bool,
        /// `EXPIRATIONS`' index.
        expiration: usize,
        job: Option<Job<Result<(), RealmsError>>>,
        error: Option<String>,
    },
    /// `RealmsInviteScreen`: a name to invite to the Realm.
    Invite {
        server: RealmServer,
        /// The invited players as the tab had them (the duplicate check).
        players: Vec<PlayerInfo>,
        name: String,
        /// `RealmsClient.invite` on a worker, then the players.
        job: Option<Job<Result<Vec<PlayerInfo>, RealmsError>>>,
        error: Option<String>,
    },
    /// `RealmsResetWorldScreen`: the 3x2 tiles that replace the slot's world.
    ResetWorld {
        server: RealmServer,
        slot: i32,
        kind: ResetKind,
        /// `RealmCreationTask`'s name and description, for `ResetKind::NewRealm`.
        creation: Option<(String, String)>,
        /// `init`'s fetcher: page 1 of each group's templates, in `TemplateGroup::ALL`'s order.
        templates: Option<[Result<WorldTemplateList, RealmsError>; 4]>,
        job: Option<Job<[Result<WorldTemplateList, RealmsError>; 4]>>,
        /// The template reset (`ResettingTemplateWorldTask`) while it runs, then its answer.
        reset: Option<RunningTask>,
        error: Option<String>,
    },
    /// `RealmsSelectWorldTemplateScreen`: a world type's templates, a page at a time.
    TemplateList {
        server: RealmServer,
        slot: i32,
        kind: ResetKind,
        /// `RealmCreationTask`'s name and description, for `ResetKind::NewRealm`.
        creation: Option<(String, String)>,
        /// `None` for the minigame list, which switches the Realm instead of resetting it.
        group: Option<TemplateGroup>,
        templates: Vec<WorldTemplate>,
        selected: Option<usize>,
        scroll: crate::ui::Scroll,
        job: Option<TemplatePages>,
        /// `SwitchMinigameTask` on a worker, from the minigame list's Select.
        select: Option<RunningTask>,
        /// `Entry.websiteButton`/`trailerButton` as drawn: (row, rect, trailer) — the
        /// click needs the row's version width, which only the draw measures.
        icons: std::cell::RefCell<Vec<(usize, [f32; 4], bool)>>,
        error: Option<String>,
    },
    /// `RealmsCreateRealmScreen`: the name and description of a Realm the service made
    /// but has not been set up yet (`RealmsMainScreen.ServerEntry.createUnitializedRealm`).
    CreateRealm {
        server: RealmServer,
        name: String,
        description: String,
        /// The field with the caret: the name (false) or the description (true).
        on_description: bool,
        error: Option<String>,
    },
    /// `RealmsSelectFileToUploadScreen`: the local worlds an upload can pick.
    UploadSelect {
        server: RealmServer,
        slot: i32,
        kind: ResetKind,
        /// `RealmCreationTask`'s name and description, for `ResetKind::NewRealm`.
        creation: Option<(String, String)>,
        worlds: Vec<crate::title::WorldEntry>,
        selected: Option<usize>,
        scroll: crate::ui::Scroll,
        /// The search box's text (`WorldSelectionList.updateFilter`).
        query: String,
    },
    /// `RealmsUploadScreen`: the pack and the body on a worker, its numbers and its answer.
    Uploading {
        server: RealmServer,
        slot: i32,
        world: crate::title::WorldEntry,
        progress: Arc<upload::UploadProgress>,
        job: Option<Job<Result<(), upload::UploadError>>>,
        error: Option<upload::UploadError>,
        /// The worker answered (done or failed): Cancel gives way to Done.
        done: bool,
        /// When the screen opened: the dots' blink (`tickCount / 10` at 20 ticks a second).
        started: Instant,
    },
    /// `RealmsCreateWorldFlow.createWorld`: the temporary world the Create New World
    /// screen described is packed and uploaded, under `AlertScreen`
    /// (`mco.create.world.reset.title`) with Cancel.
    CreateWorldUpload {
        request: CreateWorldRequest,
        progress: Arc<upload::UploadProgress>,
        job: Option<Job<Result<(), upload::UploadError>>>,
    },
    /// `RealmsPdpScreen`: the product page behind Add Realm, its picture rows and scroll.
    AddRealm {
        scroll: crate::ui::Scroll,
        /// The list's drawn height, measured in [`Screen::draw`] and read by the wheel.
        content: std::cell::Cell<f32>,
        /// The rows as last drawn, in scroll order: the click needs the heights the
        /// wrapped text gave them.
        rows: std::cell::RefCell<Vec<[f32; 4]>>,
        /// `RealmsClient.trialAvailable` (`RealmsDataFetcher.trialAvailabilityTask`): the
        /// header's trial note is shown only when this says yes.
        trial: bool,
        trial_job: Option<Job<Result<bool, RealmsError>>>,
    },
    Popup(Popup),
    /// `RealmsLongRunningMcoTaskScreen` running `GetServerDetailsTask`: the join request is on
    /// a worker (`joining`); an error stays on screen with a Back button.
    Connecting {
        server: RealmServer,
        error: Option<String>,
        /// `GetServerDetailsTask.lastScreen`: where a 6002 answer returns
        /// (`RealmsTermsScreen`'s Disagree and Escape).
        last: Box<SubScreen>,
    },
    /// `RealmsTermsScreen`: a new account must agree to the Realms terms before its first
    /// join (the service answers 6002).
    Terms {
        server: RealmServer,
        last: Box<SubScreen>,
        /// `RealmsClient.agreeToTos` on a worker; the join runs again when it succeeds.
        agree: Option<Job<Result<(), RealmsError>>>,
    },
    /// `RealmsGenericErrorScreen`: a service failure replaces the screen; OK and Escape
    /// return to `next` (`nextScreen`).
    Error {
        /// `mco.errorMessage.realmsService.realmsError` with the code, or the title itself.
        title: String,
        /// The error's message, drawn in the -2142128 blue.
        detail: String,
        next: Box<SubScreen>,
    },
}

/// The join request on its worker, and its abort flag (`LongRunningTask.aborted`).
type Joining = (Job<Result<RealmAddress, RealmsError>>, Arc<AtomicBool>);

#[derive(Clone, Debug)]
pub struct Screen {
    pub state: FetchState,
    pub subscreen: SubScreen,
    pub selected: Option<usize>,
    pub joining: Option<Joining>,
    /// Leaving a Realm (`RealmsMainScreen.leaveServer`): the list reloads when it's done.
    leaving: Option<Job<Result<(), RealmsError>>>,
    pub last_click: Option<(usize, SystemTime)>,
    /// The game's `saves` folder: `RealmsSelectFileToUploadScreen` lists it
    /// (`minecraft.gameDirectory`'s `saves`).
    saves: Option<PathBuf>,
    /// `RealmsNewsManager`: the page the header's news button opens, and whether it has
    /// not been read yet (vanilla keeps the read link in `realms_persistence.json`).
    news_link: Option<String>,
    news_job: Option<Job<Result<Option<String>, RealmsError>>>,
    news_unread: bool,
    /// `RealmsHeader`'s pending-invite count for the invite button's badge
    /// (`numberOfPendingInvites`).
    pending_invites: u32,
    pending_invites_job: Option<Job<Result<Vec<PendingInviteDto>, RealmsError>>>,
    /// `RealmsHeader.createLayout`'s join button width, measured in the draw (text plus 16,
    /// at most half of the 308 content the logo leaves).
    join_width: std::cell::Cell<f32>,
    /// The product page's selected row (`ObjectSelectionList.getSelected`).
    pub(crate) pdp_row: Option<usize>,
    /// The last click took a product-page row (`ObjectSelectionList.mouseClicked`): the
    /// keyboard focus moves to the list.
    list_clicked: bool,
    /// `ConfirmLinkScreen`'s three buttons as last drawn (`Choice::new` lays them out from
    /// the message's width).
    link_buttons: std::cell::Cell<[(f32, f32); 3]>,
    /// `RealmsTermsScreen`'s terms link as last drawn: its hit box follows the text's
    /// rendered width (`extractRenderState`'s `onLink`).
    terms_link: std::cell::Cell<[f32; 4]>,
    /// `RealmsMainScreen.notifications`: the service's messages; the first `visitUrl`
    /// becomes the list's top entry (`NotificationMessageEntry`).
    notifications: Vec<RealmsNotification>,
    notifications_job: Option<Job<Result<Vec<RealmsNotification>, RealmsError>>>,
    /// `handledSeenNotifications`: the ones `notifications/seen` answered for.
    handled_seen: Vec<String>,
    /// `notifications/dismiss` on a worker.
    dismiss_job: Option<Job<Result<(), RealmsError>>>,
    /// `NotificationMessageEntry`'s open button, then its dismiss cross, as last drawn; and
    /// the entry's height. The click needs the wrapped text's height.
    notice_rects: std::cell::Cell<[[f32; 4]; 2]>,
    notice_height: std::cell::Cell<f32>,
    /// `PopupScreen`'s two buttons as last drawn: OK, then the URL button.
    notice_buttons: std::cell::Cell<[[f32; 4]; 2]>,
    /// `PopupScreen`'s Continue and Cancel as last drawn (`buildButtonRow`'s geometry,
    /// which the message's wrapped height decides).
    popup_buttons: std::cell::Cell<[[f32; 4]; 2]>,
    /// The main list's scroll (`ObjectSelectionList`): the port drew what fit before.
    main_scroll: crate::ui::Scroll,
    /// The subscription tab's Extend and Delete button tops, as the draw laid the
    /// column out (`RealmsSubscriptionTab`'s centred stack).
    subscription_buttons: std::cell::Cell<(f32, f32)>,
    players_list: players_list::PlayersList,
    /// The original configuration page behind Invite and the invite-code flow.
    players_parent: Option<Box<SubScreen>>,
    /// `RealmsBackupScreen.Entry`'s Changes/Restore buttons as last drawn.
    backup_row_buttons: std::cell::RefCell<Vec<([f32; 4], u8)>>,
    /// The settings tab's `ScrollableLayout`: the column is taller than the tab area on
    /// short windows (vanilla scrolls it).
    settings_scroll: crate::ui::Scroll,
    /// The settings tab's held distance slider (`AbstractSliderButton.dragging`): 0 for
    /// render distance, 1 for simulation distance.
    settings_slider: Option<usize>,
    /// The other held sliders: 1 the slot options' spawn protection, 2 the edit-code
    /// expiration.
    other_slider: Option<u8>,
    /// A button press that has to wait for the settings tab's save (`Play`, the open/close
    /// toggle): `RealmsConfigureWorldScreen` saves an active tab before either runs.
    after_save: Option<AfterSave>,
    /// `RealmsConfigureWorldScreen.stateChanged`: a save, slot change or
    /// invite landed while configuring, so closing to the list resets it
    /// (`RealmsMainScreen.resetScreen`) instead of waiting for the poll.
    configure_changed: bool,
    /// Settings saves still in flight when their configure screen closed
    /// (`saveSettings` is synchronous in vanilla, so its `stateChanged`
    /// precedes the close): the list reads again when it lands, instead of
    /// racing the save with an immediate read.
    pending_saves: Vec<Job<Result<(), RealmsError>>>,
    /// `RealmsMainScreen.redirectToPdpIfNoRealms`: opened from the title screen, the first
    /// empty server list opens the product page.
    redirect_to_pdp: bool,
    /// `mco.template.select.none`'s link segment as last drawn: the empty template list's
    /// link to the content-creation page.
    template_link_rect: std::cell::Cell<[f32; 4]>,
    /// `RealmsMainScreen.trialAvailable`: the Add Realm button reads "free trial" and the
    /// product page offers "Try for free".
    trial: bool,
    trial_job: Option<Job<Result<bool, RealmsError>>>,
    /// `RealmsDataFetcher.liveStatsTask`: each Realm's online players (`getLiveStats`).
    live_players: std::collections::HashMap<i64, Vec<String>>,
    live_job: Option<Job<Result<std::collections::HashMap<i64, Vec<String>>, RealmsError>>>,
    /// `RealmsDataFetcher`'s periods: the server list every 60 s, pending invites every
    /// 10 s, news and notifications every 300 s.
    last_list_refresh: Instant,
    last_pending_refresh: Instant,
    last_news_refresh: Instant,
    /// The region list answered with the region button's press waiting: open the
    /// preference screen then (`RealmsConfigureWorldScreen.init` fetches it up front).
    region_screen_requested: bool,
    /// `RealmsTextureManager`'s world-template pictures, decoded to the 64x64
    /// `horizon/world-iconN` slots, by `(template id, image length)`.
    template_images: std::cell::RefCell<std::collections::HashMap<String, Option<Vec<u8>>>>,
    /// `RealmsSelectFileToUploadScreen`'s world icons: `icon.png` decoded, cached by the
    /// file's modified time (the same cache the title world list uses).
    world_icons: std::cell::RefCell<
        std::collections::HashMap<std::path::PathBuf, (SystemTime, Option<Vec<u8>>)>,
    >,
    /// `RealmsUtil.extractPlayerFace`: the profile resolver and skin downloader the
    /// title screen otherwise has none of (`Game` keeps its own for the tab list).
    skin_workers: SkinWorkers,
    /// The 64x64 face of each downloaded skin, by its skin location.
    skin_faces: std::cell::RefCell<std::collections::HashMap<String, Vec<u8>>>,
}

/// The title screen's own skin resolution workers (§`RealmsUtil.extractPlayerFace`).
/// Shared through `Arc` because `Screen` is cloned; `Debug` is a placeholder because the
/// resolver and downloader hold threads and files, not printable state.
#[derive(Clone)]
struct SkinWorkers {
    profiles: std::sync::Arc<std::sync::Mutex<crate::skins::Resolver>>,
    downloads: std::sync::Arc<std::sync::Mutex<crate::skins::Downloader>>,
}

impl std::fmt::Debug for SkinWorkers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkinWorkers").finish_non_exhaustive()
    }
}

/// `RealmsSettingsTab.save`'s callers: the settings are written before the action runs.
#[derive(Clone, Debug)]
enum AfterSave {
    /// `RealmsConfigureWorldScreen`'s Play: `onClose()` saves, then joins.
    Play(RealmServer),
    /// The open/close toggle: save, then `openTheWorld(false)`/`closeTheWorld()`.
    Close(i64),
    Open(i64),
}

pub enum Outcome {
    None,
    Back,
    Connect(String),
    OpenUri(String),
    /// `KeyboardHandler.setClipboard` for the title's own clipboard.
    Copy(String),
    /// `RealmsResetWorldScreen`'s Generate New World tile: `RealmsCreateWorldFlow`
    /// opens Create World and uploads the world it describes.
    CreateWorld(CreateWorldRequest),
}

impl Default for Screen {
    fn default() -> Self {
        Self::new()
    }
}

/// `GetServerDetailsTask.fetchServerAddress`: up to 40 tries, waiting `Retry-After` between
/// them; an abort stops it.
fn fetch_address(
    client: &RealmsClient,
    realm_id: i64,
    aborted: &AtomicBool,
) -> Result<RealmAddress, RealmsError> {
    for _ in 0..40 {
        if aborted.load(Ordering::Relaxed) {
            return Err(RealmsError::Timeout);
        }
        match client.join_world(realm_id) {
            Err(RealmsError::Retry(seconds)) => {
                let until = Instant::now() + Duration::from_secs(seconds.min(60));
                while Instant::now() < until && !aborted.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(100));
                }
            }
            other => return other,
        }
    }
    Err(RealmsError::Timeout)
}

/// `RealmsCreateWorldFlow.createWorld`'s worker: `createTemporaryWorldFolder`, then
/// `RealmCreationTask` → `SwitchSlotTask` → `packAndUpload`, as an upload's worker does.
fn upload_created_world(
    client: &RealmsClient,
    server: &RealmServer,
    slot: i32,
    creation: Option<&(String, String)>,
    world: &CreatedWorld,
    progress: &upload::UploadProgress,
) -> Result<(), upload::UploadError> {
    let dir = create_temporary_world(world).map_err(upload::UploadError::Failed)?;
    let result = (|| {
        if let Some((name, description)) = creation {
            client
                .initialize_realm(server.id, name, description)
                .map_err(|e| upload::UploadError::Failed(e.text()))?;
        }
        if slot != server.active_slot {
            client
                .switch_slot(server.id, slot)
                .map_err(|e| upload::UploadError::Failed(e.text()))?;
        }
        // `RealmsWorldOptions.createFromSettings`: the world's own settings, the game's
        // version as the world version.
        let options = RealmWorldOptions {
            spawn_protection: 0,
            force_game_mode: false,
            difficulty: i32::from(world.level.difficulty_id()),
            game_mode: if world.level.creative { 1 } else { 0 },
            slot_name: world.level.name.clone(),
            version: crate::save::VERSION_NAME.into(),
            compatibility: "UNVERIFIABLE".into(),
            template_id: -1,
            template_image: None,
            empty: false,
        };
        let realm_slot = RealmSlot {
            slot_id: slot,
            options,
            settings: vec![RealmSetting {
                name: "hardcore".into(),
                value: world.level.hardcore.to_string(),
            }],
        };
        upload::upload_world(client, server.id, &realm_slot, &dir, progress)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// `RealmsCreateWorldFlow.createTemporaryWorldFolder`: level.dat as
/// `WorldData.createTag(null)` writes it (no `singleplayer_uuid`), the world generation
/// and game rules, and the Create World screen's data packs moved into the world. No
/// chunks: the Realm generates them when the world first opens.
fn create_temporary_world(world: &CreatedWorld) -> std::result::Result<PathBuf, String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "horizon-realms-world-upload-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let result = (|| {
        let mut level = world.level.clone();
        level.data_packs = Some(world.data_packs.clone());
        level.write_upload(&dir).map_err(|e| e.to_string())?;
        crate::save::write_world_gen_settings_with(
            &dir,
            level.seed,
            world.world_gen,
            world.flat_settings.clone(),
            world.single_biome.as_deref(),
            world.dimensions.clone(),
        )
        .map_err(|e| e.to_string())?;
        if let Some(pack_dir) = &world.pack_dir {
            // `Files.move(tempDataPackDir, worldFolder.resolve("datapacks"))`; the
            // Create World screen's temporary folder is gone afterwards.
            crate::datapack::install(pack_dir, &dir)?;
            let _ = std::fs::remove_dir_all(pack_dir);
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(dir),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

/// `RealmsPdpScreen`'s list: the trial header (no picture) and the three features, each
/// with its 80x45 picture and the text beside it. The header's subtitle
/// (`mco.pdp.trial.description`, with `icon/trial_available`) is shown only when the service
/// says a trial is available (`trialAvailabilityTask`).
fn pdp_entries() -> [(&'static str, &'static str, &'static [&'static str]); 4] {
    [
        ("", "mco.pdp.trial.title", &["mco.pdp.trial.description"]),
        (
            "gui/realms/friends",
            "mco.pdp.friends.title",
            &["mco.pdp.friends.description"],
        ),
        (
            "gui/realms/minigames",
            "mco.pdp.minigames.title",
            &["mco.pdp.minigames.description"],
        ),
        (
            "gui/realms/private_server",
            "mco.pdp.private.title",
            &[
                "mco.pdp.private.backups",
                "mco.pdp.private.easyToManage",
                "mco.pdp.private.worldSlots",
                "mco.pdp.private.secure",
            ],
        ),
    ]
}

/// `RealmsPdpScreen.AbstractPdpEntry.getNarration`'s lines: the title and its descriptions,
/// a line each (`CommonComponents.joinLines`), the trial's only with a trial available.
fn pdp_row_lines(row: usize, trial: bool) -> Vec<String> {
    let (_, title, descriptions) = pdp_entries()[row];
    let mut lines = vec![crate::lang::get(title)];
    // `PdpList`'s header carries the trial description only with a trial available.
    if title != "mco.pdp.trial.title" || trial {
        lines.extend(descriptions.iter().map(|key| crate::lang::get(key)));
    }
    lines
}

/// `RealmsPdpScreen.AbstractPdpEntry.getNarration`: `narrator.select` of those lines.
fn pdp_row_narration(row: usize, trial: bool) -> String {
    crate::screen_narrator::translate("narrator.select", &[&pdp_row_lines(row, trial).join("\n")])
}

/// `RealmsSelectWorldTemplateScreen.fetchTemplates`: one page at a time; the list shows it
/// as it arrives and the screen chains the next page until the last or an empty one.
fn fetch_template_page(
    client: &RealmsClient,
    world_type: &str,
    page: i32,
    page_size: i32,
) -> Result<(Vec<WorldTemplate>, i32, bool), RealmsError> {
    let answer = client.fetch_world_templates(page, page_size, world_type)?;
    let empty = answer.templates.is_empty();
    Ok((
        answer.templates,
        page + 1,
        empty || last_template_page(answer.page, answer.size, answer.total),
    ))
}

/// `WorldTemplatePaginatedList.isLastPage`.
fn last_template_page(page: i32, size: i32, total: i32) -> bool {
    page > 0 && size > 0 && total > 0 && page * size >= total
}

fn wrap_lines(text: &str, atlas: &HudAtlas, width: f32) -> Vec<String> {
    crate::multiplayer::wrap(text, width, atlas)
}
fn centered(batch: &mut HudBatch, atlas: &HudAtlas, text: &str, cx: f32, y: f32, color: u32) {
    let w = HudBatch::text_width(atlas, text);
    batch.text(atlas, text, cx - (w / 2.0).floor(), y, color, true);
}

/// `RealmsResetWorldScreen.init`'s grid: three 60-wide tiles with 16 padding a side, and a
/// 16-tall spacer between the two rows (`FrameButton` is 60 wide and 69 tall: the button
/// plus its 9-tall label). The contents frame starts at `min(63, h - 187)`.
fn reset_content_y(h: f32) -> f32 {
    63.0_f32.min(h - 187.0)
}

fn reset_tile(cx: f32, top: f32, i: usize) -> (f32, f32) {
    let column = (i % 3) as f32;
    let row = (i / 3) as f32;
    (cx - 122.0 + column * 92.0, top + row * 85.0)
}

/// `Unit.humanReadable`: binary units, a tenth at GB (`mco.upload.failed.too_big`), rounded
/// half-up with Java's fixed-point formatter.
fn human_readable(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    let decimals = usize::from(unit == UNITS.len() - 1);
    format!(
        "{} {}",
        horizon_core::java_number::format_fixed(value, decimals),
        UNITS[unit]
    )
}

/// Realms upload/download percentage text (`String.format(Locale.ROOT, "%.1f", fraction * 100.0)`).
fn transfer_percent(fraction: f64) -> String {
    horizon_core::java_number::format_fixed(fraction * 100.0, 1)
}

/// The row `y` falls on in a list that starts at `top` and has scrolled `offset` pixels.
fn row_at(
    x: f32,
    y: f32,
    w: f32,
    top: f32,
    bottom: f32,
    height: f32,
    offset: f32,
) -> Option<usize> {
    let rx = ((w - ROW_WIDTH) / 2.0).floor();
    if y < top || y >= bottom || x < rx || x > rx + ROW_WIDTH {
        return None;
    }
    let row = (y - top - 2.0 + offset) / height;
    (row >= 0.0).then(|| row.floor() as usize)
}

// Keep the title screen's button tuple and its focus order at the boundary.
type Buttons = Vec<(f32, f32, f32, String, bool, u8, Option<(&'static str, f32)>)>;

#[derive(Clone, Copy)]
struct Layout {
    w: f32,
    h: f32,
    cx: f32,
}

impl Layout {
    fn new(w: f32, h: f32) -> Self {
        Self {
            w,
            h,
            cx: (w / 2.0).floor(),
        }
    }
}

struct DrawFrame<'a> {
    layout: Layout,
    batch: &'a mut HudBatch,
    atlas: &'a HudAtlas,
    caret: &'a mut crate::ui::Caret,
    focused_at: Instant,
    cursor: (f32, f32),
    list_focused: bool,
    phases: &'a mut dyn FnMut(crate::screen_draw::RenderPhase, &mut HudBatch),
}

/// The task screen replaces its parent. In particular its parent list must
/// neither receive clicks nor contribute controller stops while a task runs.
enum TaskScreen<'a> {
    Connecting,
    Download,
    Restore,
    Reset(&'a RunningTask),
}

impl SubScreen {
    fn overlay_task(&self) -> Option<TaskScreen<'_>> {
        match self {
            Self::Backups {
                download_task: Some(_),
                ..
            } => Some(TaskScreen::Download),
            Self::Backups {
                restore_job: Some(_),
                ..
            } => Some(TaskScreen::Restore),
            Self::ResetWorld {
                reset: Some(task), ..
            }
            | Self::TemplateList {
                select: Some(task), ..
            } => Some(TaskScreen::Reset(task)),
            _ => None,
        }
    }
}

impl TaskScreen<'_> {
    fn cancel_id(&self) -> u8 {
        match self {
            Self::Connecting => 52,
            Self::Restore | Self::Download => 193,
            Self::Reset(_) => 88,
        }
    }

    fn buttons(&self, Layout { w, h, cx }: Layout) -> Buttons {
        let y = task_stack_top((w, h)) + 102.0;
        vec![(
            cx - 75.0,
            y,
            150.0,
            crate::lang::get("gui.cancel"),
            true,
            self.cancel_id(),
            None,
        )]
    }

    fn draw(&self, frame: DrawFrame<'_>) {
        let DrawFrame {
            layout: Layout { w, h, cx },
            batch,
            atlas,
            ..
        } = frame;
        let top = task_stack_top((w, h));
        realms_logo(batch, atlas, cx, top);
        let title = match self {
            Self::Connecting => crate::lang::get("mco.connect.connecting"),
            Self::Restore => crate::lang::get("mco.backup.restoring"),
            Self::Download => crate::lang::get("mco.download.preparing"),
            Self::Reset(task) => task.title.lock().expect("a task title").clone(),
        };
        centered(batch, atlas, &title, cx, top + 46.0, u32::MAX);
        centered(batch, atlas, loading_dots(), cx, top + 61.0, 0xFF80_8080);
    }
}

/// Both operations on a visible row must fit the title's u8 button namespace.
fn row_button(first: u8, row: usize) -> Option<u8> {
    let offset = u8::try_from(row).ok()?.checked_mul(2)?;
    first.checked_add(offset)
}

impl Screen {
    pub fn new() -> Self {
        Self::with_saves(None)
    }

    /// The screen with the game's `saves` folder, which `RealmsSelectFileToUploadScreen`
    /// lists (`new RealmsSelectFileToUploadScreen` reads the level list).
    pub fn with_saves(saves: Option<PathBuf>) -> Self {
        // `SkinManager`'s cache under the game directory (`assets/skins`).
        let skin_root = saves
            .as_ref()
            .and_then(|saves| saves.parent())
            .unwrap_or_else(|| std::path::Path::new("."))
            .join("assets/skins");
        let mut screen = Self {
            state: FetchState::Unauthenticated,
            subscreen: SubScreen::Main,
            selected: None,
            joining: None,
            leaving: None,
            last_click: None,
            saves,
            news_link: None,
            news_job: None,
            news_unread: false,
            pending_invites: 0,
            pending_invites_job: None,
            join_width: std::cell::Cell::new(90.0),
            pdp_row: None,
            list_clicked: false,
            link_buttons: std::cell::Cell::new([(0.0, 0.0); 3]),
            terms_link: std::cell::Cell::new([0.0; 4]),
            notifications: Vec::new(),
            notifications_job: None,
            handled_seen: Vec::new(),
            dismiss_job: None,
            notice_rects: std::cell::Cell::new([[0.0; 4]; 2]),
            notice_height: std::cell::Cell::new(0.0),
            notice_buttons: std::cell::Cell::new([[0.0; 4]; 2]),
            popup_buttons: std::cell::Cell::new([[0.0; 4]; 2]),
            main_scroll: crate::ui::Scroll::default(),
            subscription_buttons: std::cell::Cell::new((0.0, 0.0)),
            players_list: players_list::PlayersList::default(),
            players_parent: None,
            backup_row_buttons: std::cell::RefCell::new(Vec::new()),
            settings_scroll: crate::ui::Scroll::default(),
            settings_slider: None,
            other_slider: None,
            after_save: None,
            configure_changed: false,
            pending_saves: Vec::new(),
            redirect_to_pdp: false,
            template_link_rect: std::cell::Cell::new([0.0; 4]),
            trial: false,
            trial_job: None,
            live_players: std::collections::HashMap::new(),
            live_job: None,
            last_list_refresh: Instant::now(),
            last_pending_refresh: Instant::now(),
            last_news_refresh: Instant::now(),
            region_screen_requested: false,
            template_images: std::cell::RefCell::new(std::collections::HashMap::new()),
            world_icons: std::cell::RefCell::new(std::collections::HashMap::new()),
            skin_workers: SkinWorkers {
                profiles: std::sync::Arc::new(std::sync::Mutex::new(crate::skins::Resolver::new())),
                downloads: std::sync::Arc::new(std::sync::Mutex::new(
                    crate::skins::Downloader::new(skin_root),
                )),
            },
            skin_faces: std::cell::RefCell::new(std::collections::HashMap::new()),
        };
        // `RealmsNewsManager`'s constructor: the stored link and read state start the
        // session (`RealmsPersistence.readFile` of the game directory's file).
        let (stored_link, stored_unread) = screen.read_news_persistence();
        screen.news_link = stored_link;
        screen.news_unread = stored_unread;
        screen.refresh();
        screen
    }

    /// `new RealmsMainScreen(lastScreen, ...)` from the title screen: vanilla sets
    /// `redirectToPdpIfNoRealms`, so a first empty list opens the product page.
    pub fn from_title(saves: Option<PathBuf>) -> Self {
        let mut screen = Self::with_saves(saves);
        screen.redirect_to_pdp = true;
        screen
    }

    /// `RealmsPersistence.getPathToData`: `realms_persistence.json` in the game
    /// directory — the saves folder's parent.
    fn news_persistence_path(&self) -> Option<PathBuf> {
        self.saves
            .as_ref()?
            .parent()
            .map(|dir| dir.join("realms_persistence.json"))
    }

    /// `RealmsPersistence.readFile`: the stored news link and its read flag; a missing
    /// or unreadable file is the fresh state.
    fn read_news_persistence(&self) -> (Option<String>, bool) {
        let Some(path) = self.news_persistence_path() else {
            return (None, false);
        };
        match std::fs::read_to_string(&path) {
            Ok(json) => {
                let data: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
                (
                    data["newsLink"].as_str().map(str::to_owned),
                    data["hasUnreadNews"].as_bool().unwrap_or(false),
                )
            }
            Err(_) => (None, false),
        }
    }

    /// `RealmsPersistence.writeFile`.
    fn write_news_persistence(&self, link: Option<&str>, unread: bool) {
        let Some(path) = self.news_persistence_path() else {
            return;
        };
        let json = serde_json::json!({ "newsLink": link, "hasUnreadNews": unread });
        let _ = std::fs::write(&path, json.to_string());
    }

    pub fn layout_state(&self) -> LayoutState {
        match &self.state {
            FetchState::Loading(_) => LayoutState::Loading,
            // A notification entry alone makes the list (`RealmsMainScreen`'s `LIST`).
            FetchState::Loaded(servers)
                if !servers.is_empty() || !self.notifications.is_empty() =>
            {
                LayoutState::List
            }
            _ => LayoutState::NoRealms,
        }
    }

    /// `AbstractSelectionList.updateNarration` over the selected server
    /// (`ServerEntry.getNarration`): the list narrates its selection as a widget line.
    pub fn narration(&self) -> Option<String> {
        if !matches!(self.subscreen, SubScreen::Main) {
            return None;
        }
        let server = self.selected_server()?;
        if server.state == "UNINITIALIZED" {
            return Some(crate::screen_narrator::translate(
                "gui.narrate.button",
                &[&crate::lang::get("mco.selectServer.uninitialized")],
            ));
        }
        Some(crate::screen_narrator::translate(
            "narrator.select",
            &[&server.name],
        ))
    }

    /// `RealmsUtil.extractPlayerFace`: a player's head in a `horizon/world-iconN` slot,
    /// resolved and downloaded on the title screen's own workers. `None` until both
    /// answers are there (or when the player has no profile or skin).
    fn face_sprite(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        uuid: Option<&str>,
        slot: usize,
    ) -> Option<String> {
        let id = uuid.and_then(horizon_client_render::auth::parse_uuid)?;
        let (value, signature) = {
            let mut profiles = self.skin_workers.profiles.lock().ok()?;
            let crate::skins::Resolve::Done(Some(profile)) =
                profiles.state_for_game(&crate::skins::NameOrId::Id(id))
            else {
                return None;
            };
            profile.textures(crate::skins::profile_property_keys())?
        };
        let textures = crate::skins::unpack(&value, signature, crate::skins::texture_uris());
        let url = textures.skin?;
        let location = crate::skins::skin_location(&crate::skins::texture_hash(&url)?);
        let mut downloads = self.skin_workers.downloads.lock().ok()?;
        if downloads.state(crate::skins::Kind::Skin, &url) != crate::skins::Download::Ready {
            return None;
        }
        // The ready list is the game's hand-off; drain it so it does not grow, then
        // read the processed 64x64 skin from the downloader's own cache.
        let _ = downloads.take_ready();
        let cached = self.skin_faces.borrow().get(&location).cloned();
        let face = match cached {
            Some(face) => face,
            None => {
                let skin = downloads.image(&location)?;
                let face = face_from_skin(skin)?;
                self.skin_faces
                    .borrow_mut()
                    .insert(location.clone(), face.clone());
                face
            }
        };
        drop(downloads);
        icon_sprite(batch, atlas, slot, &face)
    }

    /// `RealmsMainScreen.createAddRealmButton`: with a trial available the button reads
    /// "free trial" instead of "buy".
    fn add_realm_label(&self) -> String {
        if self.trial {
            crate::lang::get("mco.selectServer.freeTrial")
        } else {
            crate::lang::get("mco.selectServer.purchase")
        }
    }

    fn servers(&self) -> &[RealmServer] {
        match &self.state {
            FetchState::Loaded(servers) => servers,
            _ => &[],
        }
    }

    fn selected_server(&self) -> Option<&RealmServer> {
        self.servers().get(self.selected?)
    }

    /// `NotificationMessageEntry`'s notification: the first `visitUrl` one, as
    /// `refreshEntries` adds an entry for it and stops.
    fn notice(&self) -> Option<&RealmsNotification> {
        self.notifications
            .iter()
            .find(|notification| notification.kind == "visitUrl" && notification.url.is_some())
    }

    /// `NotificationMessageEntry.textWidth`: the row is 300 wide, 40 a side.
    fn notice_lines(&self, atlas: &HudAtlas) -> Vec<String> {
        match self.notice() {
            Some(notification) => {
                wrap_lines(&notification.visit_message(), atlas, ROW_WIDTH - 80.0)
            }
            None => Vec::new(),
        }
    }

    /// `RealmsMainScreen.markNotificationsAsSeen`: the list's entry is answered as seen
    /// once (`handledSeenNotifications` holds the ones already sent).
    fn mark_notifications_seen(&mut self) {
        let Some(uuid) = self
            .notice()
            .filter(|notification| {
                !notification.seen && !self.handled_seen.contains(&notification.uuid)
            })
            .map(|notification| notification.uuid.clone())
        else {
            return;
        };
        self.handled_seen.push(uuid.clone());
        if let Some(client) = client() {
            spawn(move || client.notifications_seen(std::slice::from_ref(&uuid)));
        }
    }

    /// `RealmsMainScreen.dismissNotification`: the service is told and the entry leaves.
    fn dismiss_notification(&mut self, uuid: &str) {
        let Some(notification) = self.notifications.iter().find(|n| n.uuid == uuid) else {
            return;
        };
        if !notification.dismissable {
            return;
        }
        let uuid = notification.uuid.clone();
        self.notifications.retain(|n| n.uuid != uuid);
        if let Some(client) = client() {
            let uuids = vec![uuid];
            self.dismiss_job = Some(spawn(move || client.notifications_dismiss(&uuids)));
        }
    }

    /// `RealmsHeader.NotificationButton.extractNotificationCounter`: the badge sits 8x8
    /// at the button's top right corner (x + width - 5, y - 3) — drawn on top of the
    /// button, so [`Self::draw`] cannot have drawn it: the buttons render after. Unread
    /// news shows notification/more; the invite button counts the service's pending
    /// invites, notification/1..5 then more. The main screen only (`draw_main`'s header).
    pub fn draw_header_badges(&self, atlas: &HudAtlas, batch: &mut HudBatch, w: f32) {
        // `RealmsHeader` belongs to the main list and the product page alike: both draw
        // the pending-invite and news badges on their buttons.
        if !matches!(self.subscreen, SubScreen::Main | SubScreen::AddRealm { .. }) {
            return;
        }
        let cx = (w / 2.0).floor();
        let badge = |count: u32| match count {
            0 => None,
            1 => Some("gui/sprites/notification/1"),
            2 => Some("gui/sprites/notification/2"),
            3 => Some("gui/sprites/notification/3"),
            4 => Some("gui/sprites/notification/4"),
            5 => Some("gui/sprites/notification/5"),
            _ => Some("gui/sprites/notification/more"),
        };
        if self.news_unread
            && let Some(sprite) = badge(u32::MAX)
            && atlas.sprites.contains_key(sprite)
        {
            crate::ui::blit_sprite(
                batch,
                atlas,
                sprite,
                cx + 154.0 - 20.0 + 15.0,
                12.0 - 3.0,
                8.0,
                8.0,
                u32::MAX,
            );
        }
        if self.pending_invites > 0
            && let Some(sprite) = badge(self.pending_invites)
            && atlas.sprites.contains_key(sprite)
        {
            crate::ui::blit_sprite(
                batch,
                atlas,
                sprite,
                cx + 154.0 - 44.0 + 15.0,
                12.0 - 3.0,
                8.0,
                8.0,
                u32::MAX,
            );
        }
    }

    /// `RealmsMainScreen.refreshServerList`.
    pub fn refresh(&mut self) {
        self.selected = None;
        let now = Instant::now();
        self.last_list_refresh = now;
        self.last_pending_refresh = now;
        self.last_news_refresh = now;
        self.news_job = client().map(|client| spawn(move || client.news_link()));
        self.notifications_job = client().map(|client| spawn(move || client.notifications()));
        // `RealmsHeader`'s invite badge counts the service's pending invites
        // (`numberOfPendingInvites`).
        self.pending_invites_job = client().map(|client| spawn(move || client.pending_invites()));
        // `RealmsDataFetcher.trialAvailabilityTask`: the footer's free-trial button.
        self.trial_job = client().map(|client| spawn(move || client.trial_available()));
        // `RealmsDataFetcher.liveStatsTask`: the rows' online faces.
        self.live_job = client().map(|client| spawn(move || client.live_players()));
        self.state = match client() {
            Some(client) => FetchState::Loading(spawn(move || client.list_worlds())),
            None => FetchState::Unauthenticated,
        };
    }

    /// `RealmsGenericErrorScreen.onClose`: the `nextScreen` returns; a bare configure
    /// screen starts its fetches again (`RealmsConfigureWorldScreen.init`).
    fn restore_after_error(&mut self, next: SubScreen) {
        self.subscreen = next;
        if matches!(
            self.subscreen,
            SubScreen::Configure {
                subscription: None,
                detail: None,
                ..
            }
        ) {
            self.start_configure_subscription();
            self.start_configure_detail();
        }
        // The download task's error returns to the backup list, which reads again.
        if matches!(self.subscreen, SubScreen::Backups { backups: None, .. }) {
            self.start_backups();
        }
    }

    /// `LongRunningTask.error`: a task's failure replaces the screen with
    /// `RealmsGenericErrorScreen(new Component(message), nextScreen)` — the generic title
    /// and the message as its detail; OK returns to the list.
    fn show_generic_error(&mut self, detail: String) {
        self.subscreen = SubScreen::Error {
            title: crate::lang::get("mco.errorMessage.generic"),
            detail,
            next: Box::new(SubScreen::Main),
        };
    }

    /// `RealmsMainScreen.openRealmsPdp`: the product page, and its `trialAvailable` check.
    fn open_pdp(&mut self) {
        let trial_job = client().map(|client| spawn(move || client.trial_available()));
        self.subscreen = SubScreen::AddRealm {
            scroll: crate::ui::Scroll::default(),
            content: std::cell::Cell::new(0.0),
            rows: std::cell::RefCell::new(Vec::new()),
            trial: false,
            trial_job,
        };
    }

    /// Picks up what the workers finished; called once a frame.
    pub fn poll(&mut self) -> Outcome {
        // `RealmsDataFetcher`'s `DataFetcher.Subscription.tick`: the main list polls its
        // tasks on their own periods while it is the screen showing.
        if matches!(self.subscreen, SubScreen::Main) {
            let now = Instant::now();
            if !matches!(self.state, FetchState::Loading(_))
                && now.duration_since(self.last_list_refresh) >= Duration::from_secs(60)
            {
                self.last_list_refresh = now;
                self.state = match client() {
                    Some(client) => FetchState::Loading(spawn(move || client.list_worlds())),
                    None => FetchState::Unauthenticated,
                };
            }
            if self.pending_invites_job.is_none()
                && now.duration_since(self.last_pending_refresh) >= Duration::from_secs(10)
            {
                self.last_pending_refresh = now;
                self.pending_invites_job =
                    client().map(|client| spawn(move || client.pending_invites()));
                self.live_job = client().map(|client| spawn(move || client.live_players()));
            }
            if self.news_job.is_none()
                && self.notifications_job.is_none()
                && now.duration_since(self.last_news_refresh) >= Duration::from_secs(300)
            {
                self.last_news_refresh = now;
                self.news_job = client().map(|client| spawn(move || client.news_link()));
                self.notifications_job =
                    client().map(|client| spawn(move || client.notifications()));
            }
        }
        let mut open_pdp_if_no_realms = false;
        if let FetchState::Loading(job) = &self.state
            && let Some(result) = take(job)
        {
            self.state = match result {
                // `RealmsServerList.updateServersList` sorts with
                // `McoServerComparator`; `openPdpIfNoRealms` then runs once.
                Ok(mut servers) => {
                    let owner = session().map(|s| s.name.clone());
                    sort_servers(&mut servers, owner.as_deref());
                    if self.redirect_to_pdp {
                        self.redirect_to_pdp = false;
                        open_pdp_if_no_realms =
                            servers.is_empty() && matches!(self.subscreen, SubScreen::Main);
                    }
                    FetchState::Loaded(servers)
                }
                Err(e) => FetchState::Error(e),
            };
        }
        if open_pdp_if_no_realms {
            self.open_pdp();
        }
        if let Some(job) = &self.news_job
            && let Some(result) = take(job)
        {
            self.news_job = None;
            if let Ok(link) = result {
                // `RealmsNewsManager.updateNewsStorage`: a link different from the stored
                // one saves itself as unread; the stored state stays otherwise.
                if link.is_some() && link != self.news_link {
                    self.write_news_persistence(link.as_deref(), true);
                    self.news_link = link;
                    self.news_unread = true;
                }
            }
        }
        if let Some(job) = &self.pending_invites_job
            && let Some(result) = take(job)
        {
            self.pending_invites_job = None;
            if let Ok(list) = result {
                self.pending_invites = list.len() as u32;
            }
        }
        if let Some(job) = &self.trial_job
            && let Some(result) = take(job)
        {
            self.trial_job = None;
            // `RealmsMainScreen.setTrialAvailable`: a failure keeps the last answer.
            if let Ok(available) = result {
                self.trial = available;
            }
        }
        if let Some(job) = &self.live_job
            && let Some(result) = take(job)
        {
            self.live_job = None;
            // `RealmsDataFetcher.liveStatsTask`: a failure keeps the last list.
            if let Ok(players) = result {
                self.live_players = players;
            }
        }
        if let Some(job) = &self.notifications_job
            && let Some(result) = take(job)
        {
            self.notifications_job = None;
            if let Ok(notifications) = result {
                self.notifications = notifications;
                self.mark_notifications_seen();
                self.show_info_popup();
            }
        }
        if let Some(job) = &self.dismiss_job
            && take(job).is_some()
        {
            self.dismiss_job = None;
        }
        if let Some(job) = &self.leaving
            && let Some(result) = take(job)
        {
            self.leaving = None;
            match result {
                Ok(()) => self.refresh(),
                Err(e) => self.state = FetchState::Error(e),
            }
        }
        // Saves that outlived their configure screen: the list is read again
        // so it shows the saved name/description, at once or when the screen
        // that is open now closes. A failure has no screen left to report to.
        let mut landed = false;
        self.pending_saves.retain(|job| match take(job) {
            Some(result) => {
                landed |= result.is_ok();
                false
            }
            None => true,
        });
        if landed {
            if matches!(self.subscreen, SubScreen::Main) {
                self.refresh();
            } else {
                self.configure_changed = true;
            }
        }
        let mut refresh = false;
        let mut refetch_detail = false;
        let mut slot_options_saved = false;
        // `RealmsConfigureWorldScreen.stateChanged` from a finished save,
        // slot change or invite in this poll.
        let mut state_changed = false;
        let mut open_region_screen = false;
        let mut saved_code = false;
        let mut refetch_codes = false;
        let mut back_to_worlds: Option<RealmServer> = None;
        let mut created = false;
        // The settings save finished: a Play or the close toggle continues.
        let mut settings_saved = false;
        // An invite-code fetch failure: `RealmsGenericErrorScreen` over the players tab.
        let mut codes_error: Option<(RealmServer, RealmsError)> = None;
        // `RestoreTask`'s failure: the error screen over the configuration screen.
        let mut restore_error: Option<(RealmServer, RealmsError)> = None;
        // `DownloadTask` answered with the links (`RealmsDownloadLatestWorldScreen`), or
        // with a service error (`RealmsGenericErrorScreen` over the backup list).
        let mut download_ready: Option<(RealmServer, i32, WorldDownload)> = None;
        let mut download_error: Option<(RealmServer, i32, RealmsError)> = None;
        // `checkDownloadSize`'s answer: the oversized warning, or the download itself.
        let mut oversized_warning: Option<(RealmServer, i32, WorldDownload, String, Instant)> =
            None;
        let mut start_download: Option<(WorldDownload, String, Arc<download::DownloadProgress>)> =
            None;
        // `LongRunningTask.error`: a reset or minigame-switch task's failure replaces the
        // screen with the generic error screen.
        let mut task_error: Option<String> = None;
        // `RealmsEditInviteCodeScreen.handleFailure` keeps the edit screen as its next.
        let mut edit_error: Option<(RealmServer, InviteCode, bool, usize, RealmsError)> = None;
        // `RealmsInviteCodesScreen.handleFailure` returns to the loaded codes list.
        let mut codes_action_error: Option<(
            RealmServer,
            Option<Result<Vec<InviteCode>, RealmsError>>,
            Option<usize>,
            RealmsError,
        )> = None;
        // A configure screen's fetch failed: `RealmsConfigureWorldScreen.createErrorScreen`
        // replaces the screen with the generic error screen.
        let mut fetch_error: Option<RealmsError> = None;
        match &mut self.subscreen {
            SubScreen::JoinCode { error, job, .. } => {
                if let Some(result) = job.as_ref().and_then(take) {
                    *job = None;
                    match result {
                        Ok(()) => {
                            self.subscreen = SubScreen::Main;
                            refresh = true;
                        }
                        Err(_) => {
                            *error = Some(crate::lang::get("mco.selectServer.joinCode.invalid"));
                        }
                    }
                }
            }
            SubScreen::PendingInvites { invites, job, .. } => {
                if let Some(result) = job.as_ref().and_then(take) {
                    *job = None;
                    *invites = Some(result);
                }
            }
            SubScreen::Configure {
                server,
                subscription,
                subscription_job,
                detail,
                detail_job,
                deleting,
                switching_slot,
                member_job,
                settings,
                tier,
                tier_job,
                regions,
                regions_job,
                saving,
                error,
                job,
                ..
            } => {
                if let Some(result) = job.as_ref().and_then(take) {
                    *job = None;
                    match result {
                        Ok(()) => {
                            let open = server.is_open();
                            server.state = if open { "CLOSED" } else { "OPEN" }.to_owned();
                            refresh = true;
                        }
                        Err(e) => *error = Some(e.text()),
                    }
                }
                if let Some(result) = subscription_job.as_ref().and_then(take) {
                    *subscription_job = None;
                    // `fetchSubscription`: the failure replaces the screen.
                    if let Err(e) = &result {
                        fetch_error = Some(e.clone());
                    }
                    *subscription = Some(result);
                }
                if let Some(result) = detail_job.as_ref().and_then(take) {
                    *detail_job = None;
                    // `RealmsConfigureWorldScreen.fetchServerData`: the detail *is* the
                    // screen's server copy (its region preference is what the settings
                    // draft starts from; the list's copy does not carry it); the failure
                    // replaces the screen.
                    if let Err(e) = &result {
                        fetch_error = Some(e.clone());
                    }
                    if let Ok(fetched) = &result {
                        *server = fetched.clone();
                    }
                    *detail = Some(result);
                }
                if let Some(result) = tier_job.as_ref().and_then(take) {
                    *tier_job = None;
                    // The tab's sliders take the ranges as they arrived; a draft opened
                    // before the answer gets its initial values now. `fetchTierConfiguration`'s
                    // failure replaces the screen.
                    if let Err(e) = &result {
                        fetch_error = Some(e.clone());
                    }
                    if let Ok(config) = result.as_ref()
                        && let Some(draft) = settings.as_mut()
                        && draft.render_distance.is_none()
                        && draft.simulation_distance.is_none()
                    {
                        draft.render_distance = config
                            .render_distance
                            .as_ref()
                            .map(RealmTierRange::current_or_default);
                        draft.simulation_distance = config
                            .sim_distance
                            .as_ref()
                            .map(RealmTierRange::current_or_default);
                    }
                    *tier = Some(result);
                }
                if let Some(result) = switching_slot.as_ref().and_then(take) {
                    *switching_slot = None;
                    match result {
                        Ok(()) => refetch_detail = true,
                        Err(e) => *error = Some(e.text()),
                    }
                }
                if let Some(result) = member_job.as_ref().and_then(take) {
                    *member_job = None;
                    match result {
                        Ok(ops) => {
                            let update = |players: &mut [PlayerInfo]| {
                                for player in players {
                                    player.operator = ops.ops.contains(&player.name);
                                }
                            };
                            update(&mut server.players);
                            if let Some(Ok(detail)) = detail {
                                update(&mut detail.players);
                            }
                        }
                        Err(e) => log::warn!("Couldn't update Realm operators: {}", e.text()),
                    }
                }
                if let Some(result) = regions_job.as_ref().and_then(take) {
                    *regions_job = None;
                    match result {
                        Ok(list) => {
                            *regions = Some(Ok(list));
                            // Only a press on the region button opens the list; the
                            // fetch on entry just fills the tab's data.
                            if self.region_screen_requested {
                                self.region_screen_requested = false;
                                open_region_screen = true;
                            }
                        }
                        // `fetchRegionData`: the failure replaces the screen.
                        Err(e) => fetch_error = Some(e),
                    }
                }
                if let Some(result) = saving.as_ref().and_then(take) {
                    *saving = None;
                    match result {
                        // `saveSettings` updates the screen's own copy and reads again; the
                        // saved distances are the tier's new current ones.
                        Ok(()) => {
                            if let Some(draft) = settings.as_ref() {
                                server.name = draft.name.trim().to_owned();
                                server.motd = Self::saved_description(&draft.description);
                                server.region_selection_preference = Some(draft.preference_dto());
                                if let Some(Ok(config)) = tier.as_mut() {
                                    let update = |range: &mut Option<RealmTierRange>,
                                                  picked: Option<i32>| {
                                        if let (Some(range), Some(picked)) =
                                            (range.as_mut(), picked)
                                        {
                                            range.current = Some(picked);
                                        }
                                    };
                                    update(&mut config.render_distance, draft.render_distance);
                                    update(&mut config.sim_distance, draft.simulation_distance);
                                }
                            }
                            refetch_detail = true;
                            settings_saved = true;
                            state_changed = true;
                        }
                        Err(e) => *error = Some(e.text()),
                    }
                }
                if let Some(result) = deleting.as_ref().and_then(take) {
                    *deleting = None;
                    match result {
                        // The Realm is gone: the list reloads without it.
                        Ok(()) => {
                            self.subscreen = SubScreen::Main;
                            self.selected = None;
                            refresh = true;
                        }
                        Err(e) => *error = Some(e.text()),
                    }
                }
            }
            SubScreen::SlotOptions { job, error, .. } => {
                if let Some(result) = job.as_ref().and_then(take) {
                    *job = None;
                    match result {
                        // `saveSlotSettings`'s `setScreen(this)`.
                        Ok(()) => {
                            slot_options_saved = true;
                            state_changed = true;
                        }
                        Err(e) => *error = Some(e.text()),
                    }
                }
            }
            SubScreen::Invite { job, error, .. } => {
                if let Some(result) = job.as_ref().and_then(take) {
                    *job = None;
                    match result {
                        Ok(players) => {
                            state_changed = true;
                            self.back_to_players();
                            if let SubScreen::Configure { server, detail, .. } = &mut self.subscreen
                            {
                                server.players.clone_from(&players);
                                if let Some(Ok(detail)) = detail {
                                    detail.players = players;
                                }
                            }
                        }
                        // `RealmsInviteScreen.onInvite`: any refusal reads as the fixed
                        // "no such player" text, not the service's own message.
                        Err(_) => {
                            *error = Some(crate::lang::get("mco.configure.world.players.error"))
                        }
                    }
                }
            }
            SubScreen::Backups {
                server,
                slot_id,
                backups,
                list_job,
                restore_job,
                download_task,
                ..
            } => {
                if let Some(result) = list_job.as_ref().and_then(take) {
                    *list_job = None;
                    // `fetchRealmsBackups`: a failure only logs; the list stays empty.
                    *backups = Some(result);
                }
                if let Some(task) = restore_job.as_ref()
                    && let Some(result) = take(&task.job)
                {
                    *restore_job = None;
                    match result {
                        // `RestoreTask`: the configuration screen again.
                        Ok(()) => back_to_worlds = Some(server.clone()),
                        Err(e) => restore_error = Some((server.clone(), e)),
                    }
                }
                if let Some(task) = download_task.as_ref()
                    && let Some(result) = take(&task.job)
                {
                    *download_task = None;
                    match result {
                        // `DownloadTask.run`: the download screen replaces the task screen.
                        Ok(download) => download_ready = Some((server.clone(), *slot_id, download)),
                        // A service error: `RealmsGenericErrorScreen(e, lastScreen)`.
                        Err(e) => download_error = Some((server.clone(), *slot_id, e)),
                    }
                }
            }
            SubScreen::DownloadLatest {
                server,
                slot_id,
                download,
                world_name,
                size_job,
                progress,
                job,
                error,
                done,
                started,
                ..
            } => {
                // `checkDownloadSize`: the HEAD runs once; an answer over the limit asks
                // (`warningAcknowledgePopupScreen`), any other starts `downloadSave`.
                if let Some(size) = size_job.as_ref().and_then(take) {
                    *size_job = None;
                    if size >= download::SIZE_LIMIT {
                        oversized_warning = Some((
                            server.clone(),
                            *slot_id,
                            download.clone(),
                            world_name.clone(),
                            *started,
                        ));
                    } else {
                        start_download =
                            Some((download.clone(), world_name.clone(), Arc::clone(progress)));
                    }
                }
                if let Some(result) = job.as_ref().and_then(take) {
                    *job = None;
                    *done = true;
                    if let Err(e) = result {
                        *error = Some(e);
                    }
                }
            }
            SubScreen::InviteCodes {
                server,
                codes,
                selected,
                list_job,
                job,
                ..
            } => {
                if let Some(result) = list_job.as_ref().and_then(take) {
                    *list_job = None;
                    match result {
                        Ok(list) => *codes = Some(Ok(list)),
                        // `handleFailure`: the failure replaced the screen with the generic
                        // error screen, whose next screen is the configuration screen.
                        Err(e) => codes_error = Some((server.clone(), e)),
                    }
                }
                if let Some(result) = job.as_ref().and_then(take) {
                    *job = None;
                    match result {
                        // A create or delete: the list reads again.
                        Ok(()) => refetch_codes = true,
                        // `handleFailure`: the generic error screen, returning to the
                        // codes list it was over.
                        Err(e) => {
                            codes_action_error =
                                Some((server.clone(), codes.clone(), *selected, e));
                        }
                    }
                }
            }
            SubScreen::ResetWorld {
                server,
                kind,
                templates,
                job,
                reset,
                ..
            } => {
                if let Some(result) = job.as_ref().and_then(take) {
                    *job = None;
                    *templates = Some(result);
                }
                if let Some(result) = reset.as_ref().map(|task| &task.job).and_then(take) {
                    *reset = None;
                    match result {
                        // `resetWorldRunnable`: the configuration screen again, the list
                        // reloaded (`RealmsMainScreen.refreshServerList`); a new Realm goes
                        // back to the list it was created from.
                        Ok(()) => match kind {
                            ResetKind::NewRealm => {
                                created = true;
                            }
                            _ => {
                                refresh = true;
                                back_to_worlds = Some(server.clone());
                            }
                        },
                        Err(e) => task_error = Some(e.text()),
                    }
                }
            }
            SubScreen::TemplateList {
                server,
                templates,
                job,
                group,
                select,
                error,
                ..
            } => {
                if let Some(result) = job.as_ref().and_then(take) {
                    *job = None;
                    match result {
                        // `fetchTemplatesAsync`: each page joins the list as it arrives;
                        // the next one is asked for while the answer is not the last page.
                        Ok((page, next_page, last)) => {
                            templates.extend(page);
                            if !last && let Some(client) = client() {
                                let world_type = group
                                    .map_or("MINIGAME", TemplateGroup::world_type)
                                    .to_owned();
                                *job = Some(spawn(move || {
                                    fetch_template_page(&client, &world_type, next_page, 10)
                                }));
                            }
                        }
                        // `fetchTemplatesAsync`: a page failure keeps the list and shows
                        // `mco.template.select.failure` when nothing arrived.
                        Err(e) => *error = Some(e.text()),
                    }
                }
                if let Some(result) = select.as_ref().map(|task| &task.job).and_then(take) {
                    *select = None;
                    match result {
                        // `SwitchMinigameTask`: the configuration screen again.
                        // `templateSelectionCallback` already called
                        // `stateChanged()` for the switch.
                        Ok(()) => {
                            back_to_worlds = Some(server.clone());
                            // Only on the minigame list (`group: None`); a
                            // reset-template completion is no `stateChanged`.
                            if group.is_none() {
                                state_changed = true;
                            }
                        }
                        Err(e) => task_error = Some(e.text()),
                    }
                }
            }
            SubScreen::AddRealm {
                trial, trial_job, ..
            } => {
                if let Some(result) = trial_job.as_ref().and_then(take) {
                    *trial_job = None;
                    // A failed ask leaves the note off, as `trialAvailable` staying false does.
                    *trial = result.unwrap_or(false);
                }
            }
            SubScreen::Uploading {
                job, error, done, ..
            } => {
                if let Some(result) = job.as_ref().and_then(take) {
                    *job = None;
                    *done = true;
                    if let Err(e) = result {
                        *error = Some(e);
                    }
                }
            }
            SubScreen::CreateWorldUpload { request, job, .. } => {
                if let Some(result) = job.as_ref().and_then(take) {
                    let request = request.clone();
                    *job = None;
                    match result {
                        // `RealmsCreateWorldFlow.createWorld`'s success: the return screen
                        // (the configuration screen) — or, for a Realm just created, it is
                        // played (`RealmsMainScreen.play(server, returnScreen, true)`).
                        Ok(()) => {
                            if request.creation.is_some() {
                                return self.start_join_after_create(request.server);
                            }
                            self.back_to_configure_worlds(request.server);
                        }
                        // `RealmsUploadCanceledException`: the reset screen it started from.
                        Err(upload::UploadError::Cancelled) => {
                            self.subscreen = Self::reset_screen(request);
                        }
                        // `RealmsGenericErrorScreen(mco.create.world.failed, lastScreen)`:
                        // the generic title over that message.
                        Err(_) => {
                            self.subscreen = SubScreen::Error {
                                title: crate::lang::get("mco.errorMessage.generic"),
                                detail: crate::lang::get("mco.create.world.failed"),
                                next: Box::new(Self::reset_screen(request)),
                            };
                        }
                    }
                }
            }
            SubScreen::EditCode {
                server,
                code,
                active,
                expiration,
                job,
                ..
            } => {
                if let Some(result) = job.as_ref().and_then(take) {
                    *job = None;
                    match result {
                        // The update or delete is saved: back to the list, which reads again.
                        Ok(()) => saved_code = true,
                        // `handleFailure`: the generic error screen, whose next is this
                        // edit screen again.
                        Err(e) => {
                            edit_error =
                                Some((server.clone(), code.clone(), *active, *expiration, e));
                        }
                    }
                }
            }
            SubScreen::Connecting { .. } => return self.poll_join(),
            SubScreen::Terms { .. } => return self.poll_terms(),
            _ => {}
        }
        if let Some(detail) = task_error {
            self.show_generic_error(detail);
        }
        if let Some((server, e)) = restore_error {
            let code = e.code();
            let detail = e.text();
            self.subscreen = SubScreen::Error {
                title: crate::lang::tr(
                    "mco.errorMessage.realmsService.realmsError",
                    &[&code as &dyn std::fmt::Display],
                ),
                detail,
                next: Box::new(configure_screen(server, ConfigureTab::Worlds)),
            };
        }
        if let Some((server, slot_id, e)) = download_error {
            // `DownloadTask.run`'s `RealmsServiceException`: the generic error screen's
            // next screen is the backup list it started from.
            let code = e.code();
            self.subscreen = SubScreen::Error {
                title: crate::lang::tr(
                    "mco.errorMessage.realmsService.realmsError",
                    &[&code as &dyn std::fmt::Display],
                ),
                detail: e.text(),
                next: Box::new(SubScreen::Backups {
                    server,
                    slot_id,
                    backups: None,
                    list_job: None,
                    restore_job: None,
                    download_task: None,
                    selected: None,
                    scroll: crate::ui::Scroll::default(),
                }),
            };
        }
        if let Some((server, slot_id, download, world_name, started)) = oversized_warning {
            // `warningAcknowledgePopupScreen(this, ...)` over the download screen.
            self.subscreen = SubScreen::Popup(Popup::DownloadOversized {
                server,
                slot_id,
                download,
                world_name,
                started,
            });
        }
        if let Some((download, world_name, progress)) = start_download {
            self.start_download(download, world_name, progress);
        }
        if let Some((server, slot_id, download)) = download_ready {
            // `DownloadTask.run`: `setScreen(new RealmsDownloadLatestWorldScreen(lastScreen,
            // worldDownload, downloadName, ...))`; its `init` checks the size.
            let world_name = Self::download_name(&server);
            let size_job = {
                let link = download.download_link.clone();
                spawn(move || download::content_length(&link))
            };
            self.subscreen = SubScreen::DownloadLatest {
                server,
                slot_id,
                download,
                world_name,
                size_job: Some(size_job),
                progress: Arc::new(download::DownloadProgress::default()),
                job: None,
                error: None,
                done: false,
                started: Instant::now(),
                speed: std::cell::Cell::new((0, Instant::now(), 0)),
            };
        }
        if let Some((server, e)) = codes_error {
            let code = e.code();
            let detail = e.text();
            self.subscreen = SubScreen::Error {
                title: crate::lang::tr(
                    "mco.errorMessage.realmsService.realmsError",
                    &[&code as &dyn std::fmt::Display],
                ),
                detail,
                next: self
                    .players_parent
                    .take()
                    .unwrap_or_else(|| Box::new(configure_screen(server, ConfigureTab::Players))),
            };
        }
        if let Some((server, code, active, expiration, e)) = edit_error {
            let error_code = e.code();
            let detail = e.text();
            self.subscreen = SubScreen::Error {
                title: crate::lang::tr(
                    "mco.errorMessage.realmsService.realmsError",
                    &[&error_code as &dyn std::fmt::Display],
                ),
                detail,
                next: Box::new(SubScreen::EditCode {
                    server,
                    code,
                    active,
                    expiration,
                    job: None,
                    error: None,
                }),
            };
        }
        if let Some((server, codes, selected, e)) = codes_action_error {
            let error_code = e.code();
            let detail = e.text();
            self.subscreen = SubScreen::Error {
                title: crate::lang::tr(
                    "mco.errorMessage.realmsService.realmsError",
                    &[&error_code as &dyn std::fmt::Display],
                ),
                detail,
                next: Box::new(SubScreen::InviteCodes {
                    server,
                    codes,
                    list_job: None,
                    job: None,
                    error: None,
                    selected,
                }),
            };
        }
        if settings_saved && let Some(action) = self.after_save.take() {
            let _ = self.run_after_save(action);
        }
        if refetch_codes {
            self.start_invite_codes();
        }
        if saved_code {
            self.back_to_codes();
        }
        if open_region_screen {
            self.open_region_preference();
        }
        if created {
            // `RealmsCreateRealmScreen.showResetWorldScreen`'s callback: the list again, read
            // from the service (`RealmsMainScreen.refreshServerList`).
            self.subscreen = SubScreen::Main;
            self.selected = None;
            self.refresh();
        }
        if let Some(e) = fetch_error {
            // `RealmsConfigureWorldScreen.createErrorScreen`: the fetch failure replaces
            // the screen; the list it was opened from returns.
            let code = e.code();
            self.subscreen = SubScreen::Error {
                title: crate::lang::tr(
                    "mco.errorMessage.realmsService.realmsError",
                    &[&code as &dyn std::fmt::Display],
                ),
                detail: e.text(),
                next: Box::new(SubScreen::Main),
            };
        }
        if let Some(server) = back_to_worlds {
            self.back_to_configure_worlds(server);
        }
        if slot_options_saved {
            self.back_to_worlds();
        }
        if refetch_detail {
            self.start_configure_detail();
        }
        self.configure_changed |= state_changed;
        if refresh {
            self.refresh();
        }
        Outcome::None
    }

    /// `GetServerDetailsTask.run` once the address came back.
    fn poll_join(&mut self) -> Outcome {
        let Some((job, _)) = &self.joining else {
            return Outcome::None;
        };
        let Some(result) = take(job) else {
            return Outcome::None;
        };
        self.joining = None;
        let SubScreen::Connecting { server, last, .. } = self.subscreen.clone() else {
            return Outcome::None;
        };
        let address = match result {
            Ok(address) => address,
            Err(e) => {
                // 6002: a new account has not agreed to the Realms terms yet; vanilla
                // shows `RealmsTermsScreen` over the screen that started the join.
                if e.code() == 6002 {
                    self.subscreen = SubScreen::Terms {
                        server,
                        last,
                        agree: None,
                    };
                    return Outcome::None;
                }
                // 6006: the world is out of date; only its owner can reset it.
                let owner = session().is_some_and(|s| server.owned_by(s.uuid));
                let detail = if e.code() == 6006 && !owner {
                    format!(
                        "{} {}",
                        crate::lang::get("mco.brokenworld.nonowner.title"),
                        crate::lang::get("mco.brokenworld.nonowner.error")
                    )
                } else {
                    e.text()
                };
                // `LongRunningTask.error`: `RealmsGenericErrorScreen` replaces the screen.
                self.show_generic_error(detail);
                return Outcome::None;
            }
        };
        let Some(target) = address.address.as_deref().and_then(connect_address) else {
            log::warn!("Horizon: Realms gave no usable address to join");
            // `GetServerDetailsTask`: the failure replaces the connecting screen.
            self.show_generic_error(crate::lang::get("mco.errorMessage.connectionFailure"));
            return Outcome::None;
        };
        match (address.resource_pack_url, address.resource_pack_hash) {
            // `new URL(..)` fails in scheduleResourcePackDownload: the pack can't download.
            (Some(url), Some(_)) if !crate::server_packs::valid_url(&url) => {
                self.show_generic_error(crate::lang::get("mco.download.resourcePack.fail"));
                Outcome::None
            }
            (Some(url), Some(hash)) => {
                let pack = RealmsPack {
                    address: target,
                    id: pack_id(&server),
                    url,
                    hash,
                };
                self.subscreen = SubScreen::Popup(Popup::ResourcePack { pack });
                Outcome::None
            }
            _ => {
                self.subscreen = SubScreen::Main;
                Outcome::Connect(target)
            }
        }
    }

    /// `RealmsTermsScreen.agreedToTos`: the service's answer, then the join again.
    fn poll_terms(&mut self) -> Outcome {
        let result = {
            let SubScreen::Terms { agree, .. } = &self.subscreen else {
                return Outcome::None;
            };
            let Some(job) = agree else {
                return Outcome::None;
            };
            take(job)
        };
        let Some(result) = result else {
            return Outcome::None;
        };
        let SubScreen::Terms { server, last, .. } = self.subscreen.clone() else {
            return Outcome::None;
        };
        match result {
            // `RealmsTermsScreen.agreedToTos`: a new `GetServerDetailsTask` with the same
            // `lastScreen`.
            Ok(()) => self.start_join_from(server, last),
            // Vanilla logs the failure and stays on the terms screen.
            Err(e) => {
                log::warn!("Horizon: couldn't agree to the Realms terms: {}", e.text());
                self.subscreen = SubScreen::Terms {
                    server,
                    last,
                    agree: None,
                };
                Outcome::None
            }
        }
    }

    pub fn focused_box(&self, (w, h): (f32, f32)) -> Option<[f32; 4]> {
        match &self.subscreen {
            SubScreen::JoinCode { .. } => {
                // The field sits at the draw's content y + 13 (`AbstractRealmsCodeScreen`'s
                // contentY, min(63, H - 94)); a hard 76 diverged on short windows.
                let content_y = joining::join_top(h);
                Some([(w / 2.0).floor() - 100.0, content_y + 13.0, 200.0, 20.0])
            }
            SubScreen::Invite { .. } => Some([(w / 2.0).floor() - 100.0, 76.0, 200.0, 20.0]),
            // `RealmsSelectFileToUploadScreen`: the 200-wide search box at header + 13.
            SubScreen::UploadSelect { .. } => Some([(w / 2.0).floor() - 100.0, 13.0, 200.0, 20.0]),
            SubScreen::CreateRealm { on_description, .. } => {
                let left = (w / 2.0).floor() - 105.0;
                let content_y = creation::create_top(h);
                Some(if *on_description {
                    [left, content_y + 54.0, 210.0, 20.0]
                } else {
                    [left, content_y + 13.0, 210.0, 20.0]
                })
            }
            SubScreen::SlotOptions { server, .. } => {
                // The labelled 150-wide name field at content top + 13.
                let content_top = options::slot_top(server);
                Some([(w / 2.0).floor() - 75.0, content_top + 13.0, 150.0, 20.0])
            }
            SubScreen::Configure {
                tab: ConfigureTab::Settings,
                settings: Some(draft),
                tier,
                ..
            } => {
                let layout = SettingsLayout::new(
                    w,
                    h,
                    matches!(tier, Some(Ok(_))),
                    self.settings_scroll.amount,
                );
                Some([
                    layout.left,
                    layout.widget_y(usize::from(draft.on_description)),
                    212.0,
                    20.0,
                ])
            }
            _ => None,
        }
    }

    pub fn focused_text(&mut self) -> Option<(crate::clipboard::FieldId, &mut String, usize)> {
        match &mut self.subscreen {
            // `RealmsJoinRealmWithCodeScreen`: `setEditable(false)` while validating.
            SubScreen::JoinCode { code, job, .. } => {
                job.is_none().then_some((REALMS_INVITE_CODE, code, 32))
            }
            // `profileName.setEditable(false)` while the invite is in flight.
            SubScreen::Invite { name, job, .. } => {
                job.is_none().then_some((REALMS_PLAYER_NAME, name, 32))
            }
            SubScreen::CreateRealm {
                name,
                description,
                on_description,
                ..
            } => Some(if *on_description {
                (REALMS_CREATE_DESC, description, 32)
            } else {
                (REALMS_CREATE_NAME, name, 32)
            }),
            SubScreen::SlotOptions { name, .. } => Some((REALMS_SLOT_NAME, name, 32)),
            // `RealmsSelectFileToUploadScreen`'s search box (`EditBox` default 32).
            SubScreen::UploadSelect { query, .. } => Some((REALMS_UPLOAD_SEARCH, query, 32)),
            SubScreen::Configure {
                tab: ConfigureTab::Settings,
                settings: Some(draft),
                ..
            } => Some(if draft.on_description {
                (
                    REALMS_SETTINGS_DESC,
                    &mut draft.description,
                    SETTINGS_FIELD_MAX_UNITS,
                )
            } else {
                (
                    REALMS_SETTINGS_NAME,
                    &mut draft.name,
                    SETTINGS_FIELD_MAX_UNITS,
                )
            }),
            _ => None,
        }
    }

    pub fn tab(&mut self) {}

    /// `TabNavigationBar.keyPressed` over the configuration screen's tab bar: with Ctrl
    /// held, a digit picks that tab (clamped to the last, as `Mth.clamp` does) and Tab
    /// steps to the next enabled one, or the previous with Shift. `None` when the key is
    /// not the bar's; otherwise whether a tab changed (the click sound).
    pub fn tab_key(
        &mut self,
        key: winit::keyboard::KeyCode,
        ctrl: bool,
        shift: bool,
    ) -> Option<bool> {
        use winit::keyboard::KeyCode;
        if !ctrl {
            return None;
        }
        let current = match &self.subscreen {
            SubScreen::Configure { tab, .. } => *tab,
            _ => return None,
        };
        let next = match key {
            KeyCode::Digit1 | KeyCode::Numpad1 => Some(0),
            KeyCode::Digit2 | KeyCode::Numpad2 => Some(1),
            KeyCode::Digit3 | KeyCode::Numpad3 => Some(2),
            KeyCode::Digit4 | KeyCode::Numpad4 => Some(3),
            KeyCode::Digit5 | KeyCode::Numpad5 => Some(4),
            KeyCode::Digit6 | KeyCode::Numpad6 => Some(5),
            KeyCode::Digit7 | KeyCode::Numpad7 => Some(6),
            KeyCode::Digit8 | KeyCode::Numpad8 => Some(7),
            KeyCode::Digit9 | KeyCode::Numpad9 => Some(8),
            KeyCode::Digit0 | KeyCode::Numpad0 => Some(9),
            KeyCode::Tab => {
                // `getNextTabIndex`'s cycle: skip the disabled tabs (an expired
                // Realm's settings tab).
                let step = if shift { -1 } else { 1 };
                let expired = match &self.subscreen {
                    SubScreen::Configure { server, .. } => server.expired,
                    _ => false,
                };
                let mut index = ConfigureTab::ALL
                    .iter()
                    .position(|tab| *tab == current)
                    .unwrap_or(0) as isize;
                for _ in 0..ConfigureTab::ALL.len() {
                    index = (index + step).rem_euclid(ConfigureTab::ALL.len() as isize);
                    if ConfigureTab::ALL[index as usize].enabled(expired) {
                        break;
                    }
                }
                Some(index as usize)
            }
            _ => None,
        };
        // `Mth.clamp(tabIndex, 0, this.tabs.size() - 1)`.
        let index = next?.min(ConfigureTab::ALL.len() - 1);
        let wanted = ConfigureTab::ALL[index];
        let expired = match &self.subscreen {
            SubScreen::Configure { server, .. } => server.expired,
            _ => false,
        };
        if !wanted.enabled(expired) || wanted == current {
            return Some(false);
        }
        // `onTabDeselected` saves an active settings tab before the new one opens.
        if current == ConfigureTab::Settings {
            self.save_settings_tab();
        }
        if let SubScreen::Configure {
            server,
            tab,
            settings,
            tier,
            ..
        } = &mut self.subscreen
            && wanted.enabled(server.expired)
        {
            // `RealmsConfigurationTab.onSelected` → `RealmsSettingsTab.updateData`: every
            // selection refills the draft from the service's Realm, not the stale one.
            if wanted == ConfigureTab::Settings {
                let mut draft = SettingsDraft::of(server);
                if let Some(Ok(config)) = tier.as_ref() {
                    draft.render_distance = config
                        .render_distance
                        .as_ref()
                        .map(RealmTierRange::current_or_default);
                    draft.simulation_distance = config
                        .sim_distance
                        .as_ref()
                        .map(RealmTierRange::current_or_default);
                }
                *settings = Some(draft);
            }
            *tab = wanted;
            return Some(true);
        }
        Some(false)
    }

    /// `AbstractSliderButton.onDrag`: the settings tab's held distance slider follows the
    /// pointer while the button stays down.
    pub fn drag(&mut self, cursor: (f32, f32), (w, h): (f32, f32)) {
        if self.drag_players(cursor.1, (w, h)) {
            return;
        }
        // `ScrollableLayout`'s held scrollbar (the settings tab's column).
        if self.settings_scroll.held()
            && let SubScreen::Configure {
                tab: ConfigureTab::Settings,
                tier,
                ..
            } = &self.subscreen
        {
            let content = settings_rows(matches!(tier, Some(Ok(_)))).1;
            self.settings_scroll.drag(cursor.1, 24.0, h - 33.0, content);
            return;
        }
        if let Some(slider) = self.other_slider {
            match slider {
                // `RealmsSlotOptionsScreen.SettingsSlider`: 0..16 with step 1.
                1 => {
                    if let SubScreen::SlotOptions {
                        server,
                        spawn_protection,
                        ..
                    } = &mut self.subscreen
                        && server.world_type == "NORMAL"
                    {
                        let x = (w / 2.0).floor() + 4.0;
                        *spawn_protection =
                            (crate::ui::slider_value(x, 150.0, cursor.0) * 16.0).round() as i32;
                    }
                }
                // `RealmsEditInviteCodeScreen.ExpirationSlider`: one choice per step.
                2 => {
                    if let SubScreen::EditCode {
                        active: true,
                        job: None,
                        expiration,
                        ..
                    } = &mut self.subscreen
                    {
                        let left = (w / 2.0).floor() - 154.0;
                        let value = crate::ui::slider_value(left, 308.0, cursor.0);
                        *expiration = (value * (EXPIRATIONS.len() - 1) as f32).round() as usize;
                    }
                }
                _ => {}
            }
            return;
        }
        let Some(which) = self.settings_slider else {
            return;
        };
        let SubScreen::Configure {
            tab: ConfigureTab::Settings,
            settings: Some(draft),
            tier,
            ..
        } = &mut self.subscreen
        else {
            return;
        };
        let Some(Ok(config)) = tier.as_ref() else {
            return;
        };
        let range = match which {
            0 => config.render_distance.as_ref(),
            _ => config.sim_distance.as_ref(),
        };
        let Some(range) = range else {
            return;
        };
        let left = (w / 2.0).floor() - 106.0;
        let value = range.from_slider(crate::ui::slider_value(left, 212.0, cursor.0));
        if which == 0 {
            draft.render_distance = Some(value);
        } else {
            draft.simulation_distance = Some(value);
        }
    }

    /// `AbstractSliderButton.onRelease`: the held slider is let go and its down
    /// sound plays. True when a slider was held, so the caller plays the click
    /// (the settings column's scrollbar release stays silent, as in options).
    pub fn release(&mut self) -> bool {
        let held = self.settings_slider.is_some() || self.other_slider.is_some();
        self.settings_slider = None;
        self.other_slider = None;
        self.settings_scroll.release();
        if let SubScreen::Configure { players_scroll, .. } = &mut self.subscreen {
            players_scroll.release();
        }
        held
    }

    /// Escape: a sub-screen goes back to the list (cancelling a join); the list goes back to
    /// the title (true). The reset screens keep vanilla's parents: the configuration screen
    /// for the reset screen, the reset screen for the two lists.
    pub fn escape(&mut self) -> bool {
        // `RealmsTermsScreen.keyPressed`: Escape is Disagree, the screen that asked returns.
        if let SubScreen::Terms { last, .. } = &self.subscreen {
            self.subscreen = *last.clone();
            return false;
        }
        // `ConfirmLinkScreen`'s no (Escape too) returns to the screen that asked.
        if let SubScreen::Popup(Popup::OpenLink { parent, .. }) = &self.subscreen {
            self.subscreen = *parent.clone();
            return false;
        }
        // `RealmsGenericErrorScreen.onClose`: the screen the error interrupted returns.
        if let SubScreen::Error { next, .. } = &self.subscreen {
            let next = *next.clone();
            self.restore_after_error(next);
            return false;
        }
        // `PopupScreen.onClose`: the notice is dismissed, the list behind it shows.
        if let SubScreen::Popup(Popup::Notice { uuid, .. }) = &self.subscreen {
            let uuid = uuid.clone();
            self.dismiss_notification(&uuid);
            self.subscreen = SubScreen::Main;
            return false;
        }
        // The close question's Escape is its Cancel: back to the settings tab with the
        // draft still in hand.
        if let SubScreen::Popup(Popup::CloseWorld {
            server,
            settings,
            detail,
            tier,
        }) = &self.subscreen
        {
            let (server, settings, detail, tier) = (
                server.clone(),
                settings.clone(),
                detail.clone(),
                tier.clone(),
            );
            self.back_to_settings(server, settings, detail, tier);
            return false;
        }
        if let SubScreen::Popup(
            Popup::RestoreBackup {
                server, slot_id, ..
            }
            | Popup::DownloadLatest {
                server, slot_id, ..
            },
        ) = &self.subscreen
        {
            let (server, slot_id) = (server.clone(), *slot_id);
            self.back_to_backups(server, slot_id);
            return false;
        }
        // `warningAcknowledgePopupScreen`'s Escape closes back to the download screen,
        // whose `checked` flag then keeps it from downloading (vanilla's own stalemate).
        if let SubScreen::Popup(Popup::DownloadOversized {
            server,
            slot_id,
            download,
            world_name,
            started,
        }) = &self.subscreen
        {
            self.subscreen = SubScreen::DownloadLatest {
                server: server.clone(),
                slot_id: *slot_id,
                download: download.clone(),
                world_name: world_name.clone(),
                size_job: None,
                progress: Arc::new(download::DownloadProgress::default()),
                job: None,
                error: None,
                done: false,
                started: *started,
                speed: std::cell::Cell::new((0, Instant::now(), 0)),
            };
            return false;
        }
        // `RealmsDownloadLatestWorldScreen.onClose`: Escape cancels the download and the
        // backup list returns.
        if let SubScreen::DownloadLatest {
            server,
            slot_id,
            progress,
            ..
        } = &self.subscreen
        {
            progress.cancel();
            let (server, slot_id) = (server.clone(), *slot_id);
            self.back_to_backups(server, slot_id);
            return false;
        }
        if matches!(self.subscreen, SubScreen::BackupInfo { .. }) {
            self.close_backup_info();
            return false;
        }
        if matches!(self.subscreen, SubScreen::Backups { .. }) {
            match &self.subscreen {
                SubScreen::Backups {
                    restore_job: Some(task),
                    ..
                } => task.abort.store(true, Ordering::Relaxed),
                SubScreen::Backups {
                    download_task: Some(task),
                    ..
                } => task.abort.store(true, Ordering::Relaxed),
                _ => {}
            }
            self.back_to_worlds_tab();
            return false;
        }
        // `RealmsEditInviteCodeScreen.onClose`: Back and Escape return to the codes list
        // while the back button is active (no request in flight).
        if matches!(
            self.subscreen,
            SubScreen::EditCode { job: Some(_), .. }
                | SubScreen::InviteCodes {
                    list_job: Some(_),
                    ..
                }
                | SubScreen::InviteCodes { job: Some(_), .. }
        ) {
            return false;
        }
        if matches!(self.subscreen, SubScreen::EditCode { job: None, .. }) {
            self.back_to_codes();
            return false;
        }
        // `PopupScreen.onClose`: the background screen returns. `RealmsPopups` builds the
        // configure screen's questions over it, so they go back there; the leave question
        // (`RealmsMainScreen.leaveClicked`) and the resource pack's (`GetServerDetailsTask`)
        // keep the list they were started from.
        if matches!(
            self.subscreen,
            SubScreen::Invite { .. } | SubScreen::InviteCodes { .. }
        ) {
            self.back_to_players_tab();
            return false;
        }
        if let SubScreen::Popup(Popup::Uninvite { parent, .. }) = &self.subscreen {
            self.subscreen = *parent.clone();
            return false;
        }
        if let SubScreen::Popup(popup) = &self.subscreen {
            let server = match popup {
                Popup::Delete(server) => Some(server.clone()),
                Popup::SwitchSlot { server, .. } | Popup::SwitchEmpty { server, .. } => {
                    Some(server.clone())
                }
                _ => None,
            };
            if let Some(server) = server {
                self.back_to_configure_worlds(server);
                return false;
            }
        }
        enum Escape {
            Title,
            List,
            /// The reset screen rebuilt like `RealmsSelectWorldTemplateScreen.onClose`'s
            /// `callback.accept(null)`: `lastScreen` keeps its `realmCreationTask` field, so
            /// the creation rides along.
            Reset(RealmServer, i32, ResetKind, Option<(String, String)>),
            Configure(RealmServer),
            /// `RealmsLongRunningMcoTaskScreen.cancel`: the tasks abort, the screen the
            /// tasks were started from returns.
            CancelTask(RealmServer),
        }
        let action = match &self.subscreen {
            SubScreen::Main => Escape::Title,
            SubScreen::ResetWorld { server, reset, .. } => {
                if let Some(task) = reset {
                    task.abort.store(true, Ordering::Relaxed);
                    Escape::CancelTask(server.clone())
                } else {
                    Escape::Configure(server.clone())
                }
            }
            SubScreen::TemplateList {
                server,
                slot,
                kind,
                creation,
                group,
                select,
                ..
            } => {
                if let Some(task) = select {
                    // The minigame switch runs in the task screen: Escape cancels it.
                    task.abort.store(true, Ordering::Relaxed);
                    Escape::CancelTask(server.clone())
                } else if group.is_none() {
                    // `RealmsWorldsTab.switchToMinigame`'s callback: the list belongs to
                    // the configuration screen, not to a reset screen.
                    Escape::Configure(server.clone())
                } else {
                    Escape::Reset(server.clone(), *slot, *kind, creation.clone())
                }
            }
            SubScreen::UploadSelect {
                server,
                slot,
                kind,
                creation,
                ..
            } => Escape::Reset(server.clone(), *slot, *kind, creation.clone()),
            SubScreen::Uploading {
                server,
                progress,
                done,
                ..
            } => {
                if *done {
                    Escape::Configure(server.clone())
                } else {
                    // `RealmsUploadScreen.keyPressed`: Escape cancels the body.
                    progress.cancel();
                    return false;
                }
            }
            // `AlertScreen.shouldCloseOnEsc` is false: Escape does nothing while the
            // generated world uploads.
            SubScreen::CreateWorldUpload { .. } => return false,
            _ => Escape::List,
        };
        match action {
            Escape::Title => return true,
            Escape::List => self.back_to_list(),
            Escape::Reset(server, slot, kind, creation) => {
                self.subscreen = SubScreen::ResetWorld {
                    server,
                    slot,
                    kind,
                    creation,
                    templates: None,
                    job: None,
                    reset: None,
                    error: None,
                };
            }
            Escape::Configure(server) => self.back_to_configure_worlds(server),
            Escape::CancelTask(server) => self.back_to_configure_worlds(server),
        }
        false
    }

    fn back_to_list(&mut self) {
        self.save_settings_tab();
        if let Some((_, aborted)) = self.joining.take() {
            aborted.store(true, Ordering::Relaxed);
        }
        // Retain a settings save still in flight (just started above, or
        // started by a tab switch): replacing the configure screen drops
        // its `saving` consumer, so the poll could never refresh on its
        // completion — and an immediate read could beat the save.
        if let SubScreen::Configure { saving, .. } = &mut self.subscreen
            && let Some(job) = saving.take()
        {
            self.pending_saves.push(job);
            // Closing abandons the action that save was started for: the
            // retained job only refreshes the list when it lands.
            self.after_save = None;
        }
        // `RealmsConfigureWorldScreen.onClose`: `stateChanged` resets the
        // list screen at once; the pending-invites screen's list reloads too
        // (its accept/decline landed service-side). A save that has not
        // landed yet refreshes from `pending_saves` in the poll instead.
        let reload =
            self.configure_changed || matches!(self.subscreen, SubScreen::PendingInvites { .. });
        self.configure_changed = false;
        self.subscreen = SubScreen::Main;
        if reload {
            self.refresh();
        }
    }

    /// Play: `RealmsMainScreen.play` → `GetServerDetailsTask` on a worker. The screen
    /// shows "Connecting to the Realm..." and stays responsive.
    fn play_selected(&mut self) -> Outcome {
        match self.selected_server() {
            Some(server) => self.start_join(server.clone()),
            None => Outcome::None,
        }
    }

    /// `RealmsMainScreen.play` for `server`, the list's or the configuration screen's.
    fn start_join(&mut self, server: RealmServer) -> Outcome {
        if !server.is_open() {
            return Outcome::None;
        }
        // `RealmsMainScreen.play(server, cancelScreen)`: the screen that asked is the
        // one `RealmsTermsScreen` returns to.
        let last = Box::new(self.subscreen.clone());
        self.start_join_from(server, last)
    }

    /// `GetServerDetailsTask` from `last`, the screen its failures and the terms screen
    /// return to.
    fn start_join_from(&mut self, server: RealmServer, last: Box<SubScreen>) -> Outcome {
        let Some(client) = client() else {
            return Outcome::None;
        };
        let aborted = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&aborted);
        let id = server.id;
        let job = spawn(move || fetch_address(&client, id, &flag));
        self.joining = Some((job, aborted));
        self.subscreen = SubScreen::Connecting {
            server,
            error: None,
            last,
        };
        Outcome::None
    }

    /// `RealmsConfigureWorldScreen.init`'s `fetchSubscription`: the subscription tab's
    /// data, on a worker.
    fn start_configure_subscription(&mut self) {
        let SubScreen::Configure {
            server,
            subscription_job,
            ..
        } = &mut self.subscreen
        else {
            return;
        };
        if subscription_job.is_some() {
            return;
        }
        if let Some(client) = client() {
            let id = server.id;
            *subscription_job = Some(spawn(move || client.subscription_for(id)));
        }
    }

    /// `RealmsConfigureWorldScreen.init`'s `fetchServerData`: the slots and players, on a
    /// worker.
    fn start_configure_detail(&mut self) {
        let SubScreen::Configure {
            server, detail_job, ..
        } = &mut self.subscreen
        else {
            return;
        };
        if detail_job.is_some() {
            return;
        }
        if let Some(client) = client() {
            let id = server.id;
            *detail_job = Some(spawn(move || client.get_own_realm(id)));
        }
        self.start_configure_tier();
        self.start_configure_regions();
    }

    /// `RealmsConfigureWorldScreen.init`'s `fetchTierConfiguration`: asked again on every
    /// entry until it answered (`tierConfigurationFetched`).
    fn start_configure_tier(&mut self) {
        let SubScreen::Configure {
            server,
            tier,
            tier_job,
            ..
        } = &mut self.subscreen
        else {
            return;
        };
        if tier.is_some() || tier_job.is_some() {
            return;
        }
        if let Some(client) = client() {
            let id = server.id;
            *tier_job = Some(spawn(move || client.get_tier_configuration(id)));
        }
    }

    /// `RealmsConfigureWorldScreen.init`'s `fetchRegionData`: the settings tab's region
    /// list, fetched on entry (not only when its button is pressed).
    fn start_configure_regions(&mut self) {
        let SubScreen::Configure {
            regions,
            regions_job,
            ..
        } = &mut self.subscreen
        else {
            return;
        };
        if regions.is_some() || regions_job.is_some() {
            return;
        }
        if let Some(client) = client() {
            *regions_job = Some(spawn(move || client.preferred_regions()));
        }
    }

    /// `RealmsInviteScreen.onInvite`: a blank name or one already invited is refused
    /// before any request; the rest goes to `RealmsClient.invite` on a worker.
    fn invite_clicked(&mut self) {
        let (name, id, already) = match &self.subscreen {
            SubScreen::Invite {
                server,
                players,
                name,
                job,
                ..
            } if job.is_none() => (
                name.clone(),
                server.id,
                // `RealmsInviteScreen.onInvite`: the duplicate check reads
                // the field whole (`equalsIgnoreCase(profileName)`); only
                // the invite itself takes the trimmed name.
                players
                    .iter()
                    .any(|p| Self::equals_ignore_case(&p.name, name)),
            ),
            _ => return,
        };
        let refusal = if is_blank(&name) {
            Some("mco.configure.world.players.error")
        } else if already {
            Some("mco.configure.world.players.invite.duplicate")
        } else {
            None
        };
        if let SubScreen::Invite { job, error, .. } = &mut self.subscreen {
            if let Some(key) = refusal {
                *error = Some(crate::lang::get(key));
                return;
            }
            if let Some(client) = client() {
                *error = None;
                *job = Some(spawn(move || {
                    client.invite_player(id, name.trim_matches(|c| c <= ' '))
                }));
            }
        }
    }

    /// A chosen region preference: back to the settings tab with it.
    fn back_to_settings(
        &mut self,
        server: RealmServer,
        settings: SettingsDraft,
        detail: Option<Result<RealmServer, RealmsError>>,
        tier: Option<Result<RealmTierConfiguration, RealmsError>>,
    ) {
        self.subscreen = SubScreen::Configure {
            server,
            tab: ConfigureTab::Settings,
            subscription: None,
            subscription_job: None,
            detail,
            detail_job: None,
            deleting: None,
            switching_slot: None,
            member_job: None,
            tier,
            tier_job: None,
            settings: Some(settings),
            players_scroll: crate::ui::Scroll::default(),
            regions: None,
            regions_job: None,
            saving: None,
            error: None,
            job: None,
        };
        self.start_configure_subscription();
        self.start_configure_detail();
    }

    /// `RealmsConfigureWorldScreen.saveSettings`: `StringUtil.isBlank(desc)
    /// ? "" : desc` — a whitespace-only description saves empty, any other
    /// keeps its spaces.
    fn saved_description(description: &str) -> String {
        if horizon_core::java_character::is_blank(description) {
            String::new()
        } else {
            description.to_owned()
        }
    }

    /// Java `String.equalsIgnoreCase`: same length, and each pair of chars
    /// equal or equal under simple upper- or lowercase mapping (so `ſ`
    /// matches `s` and the Kelvin sign matches `k`, where an ASCII-only
    /// compare would miss them).
    fn equals_ignore_case(a: &str, b: &str) -> bool {
        a.chars().count() == b.chars().count()
            && a.chars().zip(b.chars()).all(|(x, y)| {
                x == y
                    || x.to_uppercase().eq(y.to_uppercase())
                    || x.to_lowercase().eq(y.to_lowercase())
            })
    }

    /// `RealmsSettingsTab.onDeselected` → `RealmsConfigureWorldScreen.saveSettings`: the name,
    /// description and region preference through `RealmsClient.updateConfiguration`, and a
    /// changed distance through its own PUT — each only when it differs from what the service
    /// has.
    /// Whether a save request went out: the buttons that must wait for it
    /// (`Play`, the open/close toggle) continue immediately when nothing changed.
    fn save_settings_tab(&mut self) -> bool {
        let SubScreen::Configure {
            tab: ConfigureTab::Settings,
            server,
            detail,
            settings: Some(draft),
            tier,
            saving,
            ..
        } = &mut self.subscreen
        else {
            return false;
        };
        if saving.is_some() {
            return false;
        }
        let wanted = draft.preference_dto();
        let region_changed = server.region_selection_preference.as_ref().map_or(
            wanted.region_selection_preference != client::AUTOMATIC_OWNER,
            |p| *p != wanted,
        );
        let configuration_changed = draft.name.trim() != server.name
            || Self::saved_description(&draft.description) != server.motd
            || region_changed;
        let (render_distance, sim_distance) = match tier.as_ref() {
            Some(Ok(config)) => (
                changed_distance(draft.render_distance, config.render_distance.as_ref()),
                changed_distance(draft.simulation_distance, config.sim_distance.as_ref()),
            ),
            _ => (None, None),
        };
        if !configuration_changed && render_distance.is_none() && sim_distance.is_none() {
            return false;
        }
        let Some(Ok(detail)) = detail else {
            return false;
        };
        let Some(slot) = detail.slots.get(&detail.active_slot).cloned() else {
            return false;
        };
        let Some(client) = client() else {
            return false;
        };
        let (id, name, description) = (
            server.id,
            draft.name.trim().to_owned(),
            Self::saved_description(&draft.description),
        );
        *saving = Some(spawn(move || {
            if configuration_changed {
                client.update_configuration(id, &name, &description, &wanted, &slot)?;
            }
            if let Some(render_distance) = render_distance {
                client.update_render_distance(id, render_distance)?;
            }
            if let Some(simulation_distance) = sim_distance {
                client.update_simulation_distance(id, simulation_distance)?;
            }
            Ok(())
        }));
        true
    }

    /// `RealmsSettingsTab.save`'s callers: run `action` after the save request, or at once
    /// when there is nothing to save.
    fn save_then(&mut self, action: AfterSave) -> Outcome {
        if self.save_settings_tab() {
            self.after_save = Some(action);
            Outcome::None
        } else {
            self.run_after_save(action)
        }
    }

    /// The action a completed save unlocks (`RealmsConfigureWorldScreen.closeTheWorld`,
    /// `openTheWorld` and Play).
    fn run_after_save(&mut self, action: AfterSave) -> Outcome {
        match action {
            AfterSave::Play(server) => self.start_join(server),
            AfterSave::Close(id) => {
                if let SubScreen::Configure { error, job, .. } = &mut self.subscreen
                    && job.is_none()
                    && let Some(client) = client()
                {
                    *error = None;
                    *job = Some(spawn(move || client.close_realm(id)));
                }
                Outcome::None
            }
            AfterSave::Open(id) => {
                if let SubScreen::Configure { error, job, .. } = &mut self.subscreen
                    && job.is_none()
                    && let Some(client) = client()
                {
                    *error = None;
                    *job = Some(spawn(move || client.open_realm(id)));
                }
                Outcome::None
            }
        }
    }

    /// `RealmsSettingsTab.openPreferenceSelector`, once the region list is there.
    fn open_region_preference(&mut self) {
        let SubScreen::Configure {
            server,
            settings: Some(draft),
            regions: Some(Ok(list)),
            detail,
            tier,
            ..
        } = &self.subscreen
        else {
            return;
        };
        let (server, settings, regions) = (server.clone(), draft.clone(), list.clone());
        let selected = Some((settings.preference, settings.region.clone()));
        self.subscreen = SubScreen::RegionPreference {
            server,
            settings,
            regions,
            selected,
            scroll: crate::ui::Scroll::default(),
            detail: detail.clone(),
            tier: tier.clone(),
        };
    }

    /// `RealmsSlotOptionsScreen.onClose`: back to the worlds tab.
    fn back_to_worlds(&mut self) {
        let SubScreen::SlotOptions { server, .. } = &self.subscreen else {
            return;
        };
        let server = server.clone();
        self.subscreen = SubScreen::Configure {
            server,
            tab: ConfigureTab::Worlds,
            subscription: None,
            subscription_job: None,
            detail: None,
            detail_job: None,
            deleting: None,
            switching_slot: None,
            member_job: None,
            settings: None,
            players_scroll: crate::ui::Scroll::default(),
            tier: None,
            tier_job: None,
            regions: None,
            regions_job: None,
            saving: None,
            error: None,
            job: None,
        };
        self.start_configure_subscription();
        self.start_configure_detail();
    }

    /// `RealmsSlotOptionsScreen.saveSettings`: the edited slot, saved on a worker. A world
    /// that is not NORMAL keeps its stored spawn protection and force-game-mode, as
    /// vanilla does.
    fn save_slot_options(&mut self) {
        let SubScreen::SlotOptions {
            server,
            slot,
            name,
            difficulty,
            game_mode,
            force_game_mode,
            spawn_protection,
            job,
            ..
        } = &mut self.subscreen
        else {
            return;
        };
        if job.is_some() {
            return;
        }
        // `saveSettings`: ADVENTUREMAP, EXPERIENCE and INSPIRATION keep the slot's own
        // spawn protection and force toggle (the screen built theirs as 0 and false for
        // everything else, MINIGAME included); the name saves verbatim — the default
        // name stores as empty (`setWorldName`), no trim.
        let keeps_own = matches!(
            server.world_type.as_str(),
            "ADVENTUREMAP" | "EXPERIENCE" | "INSPIRATION"
        );
        let default_name = crate::lang::tr(
            "mco.configure.world.slot",
            &[&slot.slot_id as &dyn std::fmt::Display],
        );
        let slot_name = if name == &default_name {
            String::new()
        } else {
            name.clone()
        };
        let updated = RealmSlot {
            slot_id: slot.slot_id,
            options: RealmWorldOptions {
                spawn_protection: if keeps_own {
                    slot.options.spawn_protection
                } else {
                    *spawn_protection
                },
                force_game_mode: if keeps_own {
                    slot.options.force_game_mode
                } else {
                    *force_game_mode
                },
                difficulty: *difficulty as i32,
                game_mode: *game_mode as i32,
                slot_name,
                version: slot.options.version.clone(),
                compatibility: slot.options.compatibility.clone(),
                template_id: slot.options.template_id,
                template_image: slot.options.template_image.clone(),
                empty: slot.options.empty,
            },
            settings: slot.settings.clone(),
        };
        if let Some(client) = client() {
            let id = server.id;
            *job = Some(spawn(move || client.update_slot(id, &updated)));
        }
    }

    /// `RealmsInviteCodesScreen.refreshInviteCodes`: the list reads again.
    fn start_invite_codes(&mut self) {
        let SubScreen::InviteCodes {
            server,
            list_job,
            selected,
            ..
        } = &mut self.subscreen
        else {
            return;
        };
        if list_job.is_some() {
            return;
        }
        // `refreshInviteCodes` clears the selection before the list reads again.
        *selected = None;
        if let Some(client) = client() {
            let id = server.id;
            *list_job = Some(spawn_request(move || client.invite_codes(id)));
        }
    }

    /// `RealmsEditInviteCodeScreen`'s save or delete done: back to the codes list, which
    /// reads again.
    fn back_to_codes(&mut self) {
        let SubScreen::EditCode { server, .. } = &self.subscreen else {
            return;
        };
        let server = server.clone();
        self.subscreen = SubScreen::InviteCodes {
            server,
            codes: None,
            list_job: None,
            job: None,
            error: None,
            selected: None,
        };
        self.start_invite_codes();
    }

    /// `RealmsBackupScreen.fetchRealmsBackups`: the list reads again.
    fn start_backups(&mut self) {
        let SubScreen::Backups {
            server, list_job, ..
        } = &mut self.subscreen
        else {
            return;
        };
        if list_job.is_some() {
            return;
        }
        if let Some(client) = client() {
            let id = server.id;
            *list_job = Some(spawn(move || client.backups_for(id)));
        }
    }

    /// `RestoreTask`: the restore on a worker; the Worlds tab returns when it is done.
    fn start_restore(&mut self, server: RealmServer, slot_id: i32, backup: Backup) {
        let Some(client) = client() else {
            return;
        };
        let abort = Arc::new(AtomicBool::new(false));
        let job = {
            let abort = Arc::clone(&abort);
            let realm_id = server.id;
            let backup_id = backup.backup_id;
            spawn(move || {
                // `RestoreTask.run`: up to 25 tries, the service's `Retry-After` between
                // them, `pause(1L)` before the screen the restore started from returns.
                for _ in 0..25 {
                    if abort.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    match client.restore_world(realm_id, &backup_id) {
                        Ok(()) => {
                            thread::sleep(Duration::from_secs(1));
                            return Ok(());
                        }
                        Err(RealmsError::Retry(seconds)) => {
                            thread::sleep(Duration::from_secs(seconds));
                        }
                        Err(e) => return Err(e),
                    }
                }
                // Vanilla's loop just ends here; report the busy service instead of
                // leaving the task screen up forever.
                Err(RealmsError::Timeout)
            })
        };
        self.subscreen = SubScreen::Backups {
            server,
            slot_id,
            backups: None,
            list_job: None,
            restore_job: Some(RestoreTask { job, abort }),
            download_task: None,
            selected: None,
            scroll: crate::ui::Scroll::default(),
        };
    }

    /// `RealmsBackupScreen.onClose`: back to the Worlds tab.
    fn back_to_worlds_tab(&mut self) {
        let server = match &self.subscreen {
            SubScreen::Backups { server, .. } | SubScreen::BackupInfo { server, .. } => {
                server.clone()
            }
            _ => return,
        };
        self.back_to_configure_worlds(server);
    }

    /// `RealmsBackupScreen.downloadClicked`'s `downloadName`: the Realm's name and its
    /// active slot's name (`Objects.requireNonNullElse(name, "") + " (" + getSlotName + ")"`).
    fn download_name(server: &RealmServer) -> String {
        let slot = server.active_slot;
        match server.slots.get(&slot) {
            Some(slot_data) => format!("{} ({})", server.name, slot_name(&slot_data.options, slot)),
            // The detail answer carries the slots; without it only the Realm's name.
            None => server.name.clone(),
        }
    }

    /// `DownloadTask`: `RealmsClient.requestDownloadInfo` up to 25 times, waiting the
    /// service's `Retry-After` between tries (`LongRunningTask.pause`); the task screen
    /// shows `mco.download.preparing` until the links are in.
    fn start_download_task(&mut self, server: RealmServer, slot_id: i32) {
        let Some(client) = client() else {
            return;
        };
        let abort = Arc::new(AtomicBool::new(false));
        let job = {
            let abort = Arc::clone(&abort);
            let realm_id = server.id;
            spawn(move || {
                for _ in 0..25 {
                    if abort.load(Ordering::Relaxed) {
                        return Ok(WorldDownload::default());
                    }
                    match client.request_download_info(realm_id, slot_id) {
                        Ok(download) => {
                            // `DownloadTask.run`'s `pause(1L)` before the screen change.
                            thread::sleep(Duration::from_secs(1));
                            if abort.load(Ordering::Relaxed) {
                                return Ok(WorldDownload::default());
                            }
                            return Ok(download);
                        }
                        Err(RealmsError::Retry(seconds)) => {
                            thread::sleep(Duration::from_secs(seconds.min(60)));
                        }
                        Err(e) => return Err(e),
                    }
                }
                // Vanilla's loop just ends here; the task screen would stay up forever.
                Err(RealmsError::Timeout)
            })
        };
        if let SubScreen::Backups { download_task, .. } = &mut self.subscreen {
            *download_task = Some(DownloadTask { job, abort });
        }
    }

    /// `RealmsDownloadLatestWorldScreen.downloadSave`: `FileDownload` on a worker.
    fn start_download(
        &mut self,
        download: WorldDownload,
        world_name: String,
        progress: Arc<download::DownloadProgress>,
    ) {
        let Some(saves) = self.saves.clone() else {
            if let SubScreen::DownloadLatest { error, done, .. } = &mut self.subscreen {
                *error = Some(download::DownloadError::Failed(
                    "the game has no saves folder".into(),
                ));
                *done = true;
            }
            return;
        };
        let job =
            spawn(move || download::download_world(&download, &world_name, &saves, &progress));
        if let SubScreen::DownloadLatest { job: slot, .. } = &mut self.subscreen {
            *slot = Some(job);
        }
    }

    /// `RealmsBackupScreen` again: every download screen's `lastScreen`, re-initialised so
    /// the list reads again (`Gui.setScreen` calls `init`).
    fn back_to_backups(&mut self, server: RealmServer, slot_id: i32) {
        self.subscreen = SubScreen::Backups {
            server,
            slot_id,
            backups: None,
            list_job: None,
            restore_job: None,
            download_task: None,
            selected: None,
            scroll: crate::ui::Scroll::default(),
        };
        self.start_backups();
    }

    /// `warningAcknowledgePopupScreen`'s OK: `setScreen(this)`, then `downloadSave`.
    fn download_oversized_ok(&mut self) {
        let SubScreen::Popup(Popup::DownloadOversized {
            server,
            slot_id,
            download,
            world_name,
            started,
        }) = &self.subscreen
        else {
            return;
        };
        let (server, slot_id, download, world_name, started) = (
            server.clone(),
            *slot_id,
            download.clone(),
            world_name.clone(),
            *started,
        );
        let progress = Arc::new(download::DownloadProgress::default());
        self.subscreen = SubScreen::DownloadLatest {
            server,
            slot_id,
            download: download.clone(),
            world_name: world_name.clone(),
            size_job: None,
            progress: Arc::clone(&progress),
            job: None,
            error: None,
            done: false,
            started,
            speed: std::cell::Cell::new((0, Instant::now(), 0)),
        };
        self.start_download(download, world_name, progress);
    }

    fn players_ready(&self) -> bool {
        matches!(
            self.subscreen,
            SubScreen::Configure {
                tab: ConfigureTab::Players,
                detail: Some(Ok(_)),
                subscription: Some(Ok(_)),
                regions: Some(Ok(_)),
                tier: Some(Ok(_)),
                ..
            }
        )
    }

    pub(crate) fn click_player_action(&mut self, action: PlayerAction) -> Outcome {
        if !self.players_ready() {
            return Outcome::None;
        }
        let SubScreen::Configure {
            server,
            detail: Some(Ok(detail)),
            switching_slot,
            member_job,
            ..
        } = &mut self.subscreen
        else {
            return Outcome::None;
        };
        if member_job.is_some() || switching_slot.is_some() {
            return Outcome::None;
        }
        let id = match action {
            PlayerAction::Op(id) | PlayerAction::Deop(id) | PlayerAction::Remove(id) => id,
        };
        if id == 0 {
            return Outcome::None;
        }
        let Some(player) = detail.players.iter().find(|p| player_uuid(p) == Some(id)) else {
            return Outcome::None;
        };
        match action {
            PlayerAction::Remove(_) => {
                let player = player.clone();
                let parent = Box::new(std::mem::replace(&mut self.subscreen, SubScreen::Main));
                self.subscreen = SubScreen::Popup(Popup::Uninvite { player, parent });
            }
            PlayerAction::Op(_) | PlayerAction::Deop(_) => {
                let op = matches!(action, PlayerAction::Op(_));
                if player.operator != op
                    && let Some(client) = client()
                {
                    let realm = server.id;
                    let uuid = format!("{id:032x}");
                    *member_job = Some(spawn(move || {
                        if op {
                            client.op_player(realm, &uuid)
                        } else {
                            client.deop_player(realm, &uuid)
                        }
                    }));
                }
            }
        }
        Outcome::None
    }

    fn confirm_player_removal(
        &mut self,
        player: &PlayerInfo,
        parent: SubScreen,
        uninvite: impl FnOnce(i64, u128),
    ) {
        self.subscreen = parent;
        if let Some(uuid) = player_uuid(player)
            && let SubScreen::Configure {
                server,
                detail: Some(Ok(detail)),
                ..
            } = &mut self.subscreen
        {
            server.players.retain(|p| player_uuid(p) != Some(uuid));
            detail.players.retain(|p| player_uuid(p) != Some(uuid));
            uninvite(server.id, uuid);
        }
    }

    fn back_to_players_tab(&mut self) {
        let server = match &self.subscreen {
            SubScreen::Invite { server, .. }
            | SubScreen::InviteCodes { server, .. }
            | SubScreen::EditCode { server, .. } => server.clone(),
            _ => return,
        };
        if let Some(parent) = self.players_parent.take() {
            self.subscreen = *parent;
        } else {
            self.restore_after_error(configure_screen(server, ConfigureTab::Players));
        }
    }

    /// `RealmsInviteScreen.onClose`: back to the configuration page that opened it.
    fn back_to_players(&mut self) {
        if matches!(self.subscreen, SubScreen::Invite { .. }) {
            self.back_to_players_tab();
        }
    }

    /// `RealmsConfigureWorldScreen` with the worlds tab, its data read again: the screen a
    /// finished reset (or upload) leaves (`resetWorldRunnable`, `getNewScreen`).
    fn back_to_configure_worlds(&mut self, server: RealmServer) {
        self.subscreen = SubScreen::Configure {
            server,
            tab: ConfigureTab::Worlds,
            subscription: None,
            subscription_job: None,
            detail: None,
            detail_job: None,
            deleting: None,
            switching_slot: None,
            member_job: None,
            settings: None,
            players_scroll: crate::ui::Scroll::default(),
            tier: None,
            tier_job: None,
            regions: None,
            regions_job: None,
            saving: None,
            error: None,
            job: None,
        };
        self.start_configure_subscription();
        self.start_configure_detail();
    }

    /// `RealmsWorldsTab.resetButtonPressed`: a minigame Realm picks another template, any other
    /// Realm replaces the active slot's world.
    fn reset_button(&mut self) {
        let SubScreen::Configure {
            server,
            tab: ConfigureTab::Worlds,
            detail: Some(Ok(detail)),
            ..
        } = &self.subscreen
        else {
            return;
        };
        let server = server.clone();
        let slot = server.active_slot;
        if server.world_type == "MINIGAME" {
            self.open_template_list(server, slot, ResetKind::Reset, None, None);
            return;
        }
        let empty = detail
            .slots
            .get(&detail.active_slot)
            .is_none_or(|slot| slot.options.empty);
        let kind = if empty {
            ResetKind::Empty
        } else {
            ResetKind::Reset
        };
        self.open_reset_world(server, slot, kind);
    }

    /// `new RealmsResetWorldScreen`: `init` asks the service for page 1 of each group.
    fn open_reset_world(&mut self, server: RealmServer, slot: i32, kind: ResetKind) {
        let job = client().map(|client| {
            spawn(move || {
                [
                    client.fetch_world_templates(1, 10, "NORMAL"),
                    client.fetch_world_templates(1, 10, "ADVENTUREMAP"),
                    client.fetch_world_templates(1, 10, "EXPERIENCE"),
                    client.fetch_world_templates(1, 10, "INSPIRATION"),
                ]
            })
        });
        self.subscreen = SubScreen::ResetWorld {
            server,
            slot,
            kind,
            creation: None,
            templates: None,
            job,
            reset: None,
            error: None,
        };
    }

    /// `new RealmsSelectWorldTemplateScreen`: its first page (the reset screen's when it has
    /// one) and the rest of the pages, then the list.
    fn open_template_list(
        &mut self,
        server: RealmServer,
        slot: i32,
        kind: ResetKind,
        creation: Option<(String, String)>,
        group: Option<TemplateGroup>,
    ) {
        let prefetched = match (&self.subscreen, group) {
            (
                SubScreen::ResetWorld {
                    templates: Some(lists),
                    ..
                },
                Some(wanted),
            ) => lists[wanted.index()].clone().ok(),
            _ => None,
        };
        let (templates, next_page, page_size) = match prefetched {
            Some(page) => (page.templates, page.page + 1, page.size.max(10)),
            // `new WorldTemplatePaginatedList(10)`: page 0 of ten, so page 1 is next.
            None => (Vec::new(), 1, 10),
        };
        let job = client().map(|client| {
            let world_type = group
                .map_or("MINIGAME", TemplateGroup::world_type)
                .to_owned();
            spawn(move || fetch_template_page(&client, world_type.as_str(), next_page, page_size))
        });
        self.subscreen = SubScreen::TemplateList {
            server,
            slot,
            kind,
            creation,
            group,
            templates,
            selected: None,
            scroll: crate::ui::Scroll::default(),
            job,
            select: None,
            icons: std::cell::RefCell::new(Vec::new()),
            error: None,
        };
    }

    /// `RealmsSelectWorldTemplateScreen.selectTemplate`: the minigame task, or the reset.
    /// `RealmsSelectFileToUploadScreen.upload`: the selected row of the filtered list
    /// opens the upload screen (the button and a row's Enter both run it).
    fn upload_selected(&mut self) {
        let SubScreen::UploadSelect {
            server,
            slot,
            creation,
            worlds,
            selected,
            query,
            ..
        } = &self.subscreen
        else {
            return;
        };
        let Some(world) = selected
            .and_then(|i| {
                worlds
                    .iter()
                    .filter(|world| upload_matches(world, query))
                    .nth(i)
            })
            .cloned()
        else {
            return;
        };
        let (server, slot) = (server.clone(), *slot);
        let creation = creation.clone();
        self.start_upload(server, slot, world, creation);
    }

    fn select_template(&mut self) {
        let t = crate::lang::get;
        let SubScreen::TemplateList {
            server,
            slot,
            kind,
            creation,
            group,
            templates,
            selected,
            ..
        } = &self.subscreen
        else {
            return;
        };
        let Some(template) = selected.and_then(|i| templates.get(i)).cloned() else {
            return;
        };
        let (server, slot, kind, group) = (server.clone(), *slot, *kind, *group);
        let creation = creation.clone();
        if group.is_none() {
            // `RealmsWorldsTab.templateSelectionCallback`: `stateChanged()` for a
            // MINIGAME template, before `SwitchMinigameTask` starts.
            self.configure_changed = true;
            // `SwitchMinigameTask`: `putIntoMinigameMode`, then the configuration screen; the
            // task asks again when the service says no (`for i = 0; i < 25`).
            let task = client().map(|client| {
                let (realm_id, minigame) = (server.id, template.id.clone());
                let title = Arc::new(Mutex::new(t("mco.minigame.world.starting.screen.title")));
                let abort = Arc::new(AtomicBool::new(false));
                let job = {
                    let abort = Arc::clone(&abort);
                    spawn(move || {
                        for _ in 0..25 {
                            if abort.load(Ordering::Relaxed) {
                                return Ok(());
                            }
                            if client.put_into_minigame_mode(realm_id, &minigame)? {
                                break;
                            }
                        }
                        Ok(())
                    })
                };
                RunningTask { job, title, abort }
            });
            if let SubScreen::TemplateList { select, .. } = &mut self.subscreen {
                *select = task;
            }
            return;
        }
        // `ResettingTemplateWorldTask`: the reset screen again, `runResetTasks`' task list
        // running in a `RealmsLongRunningMcoTaskScreen` whose title follows each task.
        let first = creation
            .as_ref()
            .map_or_else(|| t(kind.task_title()), |_| t("mco.create.world.wait"));
        let task = client().map(|client| {
            let (realm_id, active, template_id) = (server.id, server.active_slot, template.id);
            let title = Arc::new(Mutex::new(first));
            let abort = Arc::new(AtomicBool::new(false));
            let job = {
                let (title, abort) = (Arc::clone(&title), Arc::clone(&abort));
                let creation = creation.clone();
                spawn(move || {
                    // `runResetTasks`: `RealmCreationTask` runs before the slot switch and
                    // the reset, then `SwitchSlotTask` when the slot is not the active one.
                    if let Some((name, description)) = creation.as_ref() {
                        client.initialize_realm(realm_id, name, description)?;
                    }
                    if abort.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    if slot != active {
                        *title.lock().expect("a task title") =
                            t("mco.minigame.world.slot.screen.title");
                        client.switch_slot(realm_id, slot)?;
                        if abort.load(Ordering::Relaxed) {
                            return Ok(());
                        }
                    }
                    *title.lock().expect("a task title") = t(kind.task_title());
                    let template_id = template_id.parse::<i64>().map_err(|_| RealmsError::Parse)?;
                    client
                        .reset_world_with_template(realm_id, template_id)
                        .map(drop)
                })
            };
            RunningTask { job, title, abort }
        });
        self.subscreen = SubScreen::ResetWorld {
            server,
            slot,
            kind,
            creation: creation.clone(),
            templates: None,
            job: None,
            reset: task,
            error: None,
        };
    }

    /// `RealmsUploadScreen`: the local world's folder on a worker, packed and posted.
    fn start_upload(
        &mut self,
        server: RealmServer,
        slot: i32,
        world: crate::title::WorldEntry,
        creation: Option<(String, String)>,
    ) {
        let Some(saves) = self.saves.clone() else {
            return;
        };
        let progress = Arc::new(upload::UploadProgress::default());
        let job = client().map(|client| {
            let progress = Arc::clone(&progress);
            let active = server.active_slot;
            let options =
                RealmWorldOptions {
                    // `RealmsWorldOptions.createFromSettings`: the world's own settings, its saved
                    // version as the world version.
                    spawn_protection: 0,
                    force_game_mode: false,
                    difficulty: crate::save::Level::read_summary(&saves.join(&world.folder))
                        .map_or(2, |level| {
                            crate::title::DIFFICULTIES
                                .iter()
                                .position(|d| *d == level.difficulty)
                                .unwrap_or(2) as i32
                        }),
                    game_mode: world.game_mode,
                    slot_name: world.name.clone(),
                    version: world.version.clone(),
                    compatibility: "UNVERIFIABLE".into(),
                    template_id: -1,
                    template_image: None,
                    empty: false,
                };
            let realm_slot = RealmSlot {
                slot_id: slot,
                options,
                settings: vec![RealmSetting {
                    name: "hardcore".into(),
                    value: world.hardcore.to_string(),
                }],
            };
            let world_dir = saves.join(&world.folder);
            spawn(move || {
                let archive = upload::pack_world(&world_dir, &progress)?;
                if progress.is_cancelled() {
                    return Err(upload::UploadError::Cancelled);
                }
                // `RealmsUploadScreen.init`'s tasks: `RealmCreationTask` (initializeRealm) runs
                // first, then the slot switch, then the upload itself.
                if let Some((name, description)) = creation.as_ref() {
                    client
                        .initialize_realm(server.id, name, description)
                        .map_err(|e| upload::UploadError::Failed(e.text()))?;
                }
                if progress.is_cancelled() {
                    return Err(upload::UploadError::Cancelled);
                }
                // `RealmsUploadScreen.init`: `SwitchSlotTask` first, when the slot isn't active.
                if slot != active {
                    client
                        .switch_slot(server.id, slot)
                        .map_err(|e| upload::UploadError::Failed(e.text()))?;
                }
                upload::upload_archive(&client, server.id, &realm_slot, archive, &progress)
            })
        });
        self.subscreen = SubScreen::Uploading {
            server,
            slot,
            world,
            progress,
            job,
            error: None,
            done: false,
            started: Instant::now(),
        };
    }

    /// `RealmsCreateWorldFlow.createWorld`: the Create New World screen's settings become
    /// a temporary world (`createTemporaryWorldFolder`) that is packed and uploaded into
    /// the slot; `AlertScreen` (`mco.create.world.reset.title`) shows while it runs.
    pub fn start_create_world_upload(&mut self, request: CreateWorldRequest, world: CreatedWorld) {
        let progress = Arc::new(upload::UploadProgress::default());
        let job = client().map(|client| {
            let progress = Arc::clone(&progress);
            let server = request.server.clone();
            let slot = request.slot;
            let creation = request.creation.clone();
            spawn(move || {
                upload_created_world(&client, &server, slot, creation.as_ref(), &world, &progress)
            })
        });
        if job.is_none() {
            // The upload cannot run without the account's session: the same failure the
            // service's refusal would show, back to the reset screen.
            self.subscreen = SubScreen::Error {
                title: crate::lang::get("mco.errorMessage.generic"),
                detail: crate::lang::get("mco.create.world.failed"),
                next: Box::new(Self::reset_screen(request)),
            };
            return;
        }
        self.subscreen = SubScreen::CreateWorldUpload {
            request,
            progress,
            job,
        };
    }

    /// The Create New World screen's Back for the Generate New World tile
    /// (`CreateWorldScreen.openFresh`'s cancel): the screen the reset screen was opened
    /// from — the configuration screen, or the list for a Realm being created.
    pub fn cancel_create_world(&mut self, request: CreateWorldRequest) {
        match request.kind {
            ResetKind::NewRealm => {
                self.subscreen = SubScreen::Main;
                self.selected = None;
                self.refresh();
            }
            ResetKind::Reset | ResetKind::Empty => self.back_to_configure_worlds(request.server),
        }
    }

    /// `RealmsResetWorldScreen` again, as the reset's own tasks return to it.
    fn reset_screen(request: CreateWorldRequest) -> SubScreen {
        SubScreen::ResetWorld {
            server: request.server,
            slot: request.slot,
            kind: request.kind,
            creation: request.creation,
            templates: None,
            job: None,
            reset: None,
            error: None,
        }
    }

    /// `RealmsMainScreen.play(server, returnScreen, true)` for a Realm that was just
    /// initialized: the address request without the list's Play gate (the list has not
    /// reloaded the Realm yet).
    fn start_join_after_create(&mut self, server: RealmServer) -> Outcome {
        let last = Box::new(self.subscreen.clone());
        self.start_join_from(server, last)
    }

    /// `new RealmsSelectFileToUploadScreen`: the game's own worlds (`WorldSelectionList`), as the
    /// title screen lists them.
    fn open_upload_select(
        &mut self,
        server: RealmServer,
        slot: i32,
        kind: ResetKind,
        creation: Option<(String, String)>,
    ) {
        let mut worlds = self
            .saves
            .as_deref()
            .map(crate::title::list_worlds)
            .unwrap_or_default();
        // LevelSummary.canUpload excludes worlds that require manual conversion.
        worlds.retain(|world| !world.manual_conversion);
        self.subscreen = SubScreen::UploadSelect {
            server,
            slot,
            kind,
            creation,
            worlds,
            selected: None,
            scroll: crate::ui::Scroll::default(),
            query: String::new(),
        };
    }

    pub fn click(&mut self, hit: Option<u8>, x: f32, y: f32, (w, h): (f32, f32)) -> Outcome {
        self.list_clicked = false;
        if let Some(task) = self.subscreen.overlay_task() {
            return if hit == Some(task.cancel_id()) {
                self.click_back()
            } else {
                Outcome::None
            };
        }
        match self.subscreen {
            SubScreen::Main => self.click_main(hit, (x, y), (w, h)),
            SubScreen::AddRealm { .. } => self.click_add_realm(hit, x, y),
            SubScreen::JoinCode { .. } => self.click_join_code(hit),
            SubScreen::PendingInvites { .. } => self.click_pending_invites(hit, (x, y), (w, h)),
            SubScreen::Terms { .. } => self.click_terms(hit, x, y),
            SubScreen::Connecting { .. } => {
                if hit == Some(TaskScreen::Connecting.cancel_id()) {
                    self.click_back()
                } else {
                    Outcome::None
                }
            }
            SubScreen::Error { .. } => {
                if hit == Some(91) {
                    self.click_back()
                } else {
                    Outcome::None
                }
            }
            SubScreen::Configure { .. } => self.click_configure(hit, (x, y), (w, h)),
            SubScreen::SlotOptions { .. } => self.click_slot_options(hit, x, y, w),
            SubScreen::RegionPreference { .. } => self.click_region_preference(hit, (x, y), (w, h)),
            SubScreen::Invite { .. } => self.click_invite(hit),
            SubScreen::InviteCodes { .. } => self.click_invite_codes(hit, (x, y), (w, h)),
            SubScreen::EditCode { .. } => self.click_edit_code(hit, x, y, w),
            SubScreen::Backups { .. } => self.click_backups(hit, (x, y), (w, h)),
            SubScreen::BackupInfo { .. } => {
                if hit == Some(191) {
                    self.click_back()
                } else {
                    Outcome::None
                }
            }
            SubScreen::DownloadLatest { .. } => {
                if hit == Some(195) {
                    self.click_back()
                } else {
                    Outcome::None
                }
            }
            SubScreen::Popup(_) => self.click_popup(hit),
            SubScreen::CreateRealm { .. } => self.click_create_realm(hit, (x, y), (w, h)),
            SubScreen::ResetWorld { .. } => self.click_reset_world(hit, (x, y), (w, h)),
            SubScreen::TemplateList { .. } => self.click_template_list(hit, (x, y), (w, h)),
            SubScreen::UploadSelect { .. } => self.click_upload_select(hit, (x, y), (w, h)),
            SubScreen::Uploading { .. } => self.click_uploading(hit),
            SubScreen::CreateWorldUpload { .. } => self.click_create_world_upload(hit),
        }
    }

    fn click_back(&mut self) -> Outcome {
        self.escape();
        Outcome::None
    }

    /// The active `FrameButton` hitbox, shared by dispatch and click feedback.
    pub(crate) fn reset_tile_at(&self, x: f32, y: f32, (w, h): (f32, f32)) -> Option<usize> {
        if !matches!(self.subscreen, SubScreen::ResetWorld { reset: None, .. }) {
            return None;
        }
        (0..6).find(|&i| {
            let (tx, ty) = reset_tile((w / 2.0).floor(), reset_content_y(h), i);
            crate::ui::hovered((x, y), tx, ty, 60.0, 69.0)
        })
    }

    /// `RealmsMainScreen.leaveClicked`: someone else's Realm only, and only the question:
    /// nothing is sent until Continue.
    fn leave_clicked(&mut self, me: Option<u128>) {
        if let Some(server) = self.selected_server().cloned()
            && let Some(me) = me
            && !server.owned_by(me)
        {
            self.subscreen = SubScreen::Popup(Popup::Leave(server));
        }
    }

    /// `ConfirmLinkScreen.confirmLink`'s press: the confirm, over the screen that asked.
    fn open_link(&mut self, url: String) {
        // `ConfirmLinkScreen.confirmLink`: no link, no question. An empty URI would be
        // handed to the desktop's opener, which opens the game directory.
        if url.trim().is_empty() {
            return;
        }
        let parent = self.subscreen.clone();
        self.subscreen = SubScreen::Popup(Popup::OpenLink {
            url,
            parent: Box::new(parent),
            open_parent: None,
        });
    }

    /// `RealmsMainScreen`'s notifications answer: the first `InfoPopup` with a translated
    /// title opens its `PopupScreen` over the list, marked seen (`buildScreen`).
    fn show_info_popup(&mut self) {
        if !matches!(self.subscreen, SubScreen::Main) {
            return;
        }
        let Some((uuid, title, message, image, url)) = self.notifications.iter().find_map(|n| {
            if n.kind != "infoPopup" {
                return None;
            }
            let title = n.info_title()?;
            Some((
                n.uuid.clone(),
                title,
                n.info_message(),
                n.image.clone(),
                n.info_url_button(),
            ))
        }) else {
            return;
        };
        if !self.handled_seen.contains(&uuid) {
            self.handled_seen.push(uuid.clone());
            if let Some(client) = client() {
                let seen = uuid.clone();
                spawn(move || client.notifications_seen(std::slice::from_ref(&seen)));
            }
        }
        self.subscreen = SubScreen::Popup(Popup::Notice {
            uuid,
            title,
            message,
            image,
            url,
        });
    }

    /// The product page's list is on screen: a Tab stop, and the arrows' target while no
    /// button has the keyboard (`ObjectSelectionList`).
    pub fn pdp_list(&self) -> bool {
        matches!(self.subscreen, SubScreen::AddRealm { .. })
    }

    /// A list takes the keyboard while no button has it: the server list on the main
    /// screen, the product page's rows behind Add Realm.
    pub fn list_stop(&self) -> bool {
        // Every `ObjectSelectionList` is a keyboard stop: its Enter is the row's action.
        matches!(
            self.subscreen,
            SubScreen::Main
                | SubScreen::UploadSelect { .. }
                | SubScreen::TemplateList { select: None, .. }
                | SubScreen::RegionPreference { .. }
        ) || self.pdp_list()
    }

    /// `ObjectSelectionList.nextFocusPath` over the server list: from no row an arrow takes
    /// the near end, as `nextEntry` does.
    pub fn main_arrow(&mut self, up: bool) -> bool {
        if !matches!(self.subscreen, SubScreen::Main) {
            return false;
        }
        let len = self.servers().len();
        if len == 0 {
            return false;
        }
        self.selected = Some(match self.selected {
            None if up => len - 1,
            None => 0,
            Some(row) if up => row.saturating_sub(1),
            Some(row) => (row + 1).min(len - 1),
        });
        true
    }

    /// `ServerEntry.keyPressed`'s Enter: an uninitialized entry creates a Realm, a playable
    /// one plays; any other row does nothing.
    pub fn activate_selected(&mut self) -> Outcome {
        // `ObjectSelectionList.Entry.keyPressed`'s `isSelection` for the other lists.
        match &self.subscreen {
            SubScreen::UploadSelect { .. } => {
                self.upload_selected();
                return Outcome::None;
            }
            SubScreen::TemplateList {
                select: None,
                selected: Some(_),
                ..
            } => {
                self.select_template();
                return Outcome::None;
            }
            SubScreen::RegionPreference {
                selected: Some(_), ..
            } => {
                return self.click(Some(87), 0.0, 0.0, (854.0, 480.0));
            }
            _ => {}
        }
        if !matches!(self.subscreen, SubScreen::Main) {
            return Outcome::None;
        }
        let Some(server) = self.selected_server().cloned() else {
            return Outcome::None;
        };
        if server.state == "UNINITIALIZED" {
            self.subscreen = SubScreen::CreateRealm {
                name: String::new(),
                description: String::new(),
                server,
                on_description: false,
                error: None,
            };
            return Outcome::None;
        }
        // `ServerEntry.keyPressed`: `isSelection` plays only when
        // `shouldPlayButtonBeActive` says so.
        if can_play(&server, session().map(|s| s.uuid)) {
            self.start_join(server)
        } else {
            Outcome::None
        }
    }

    /// `ObjectSelectionList.nextFocusPath`'s `ArrowNavigation` over the product page: with
    /// no row selected an arrow takes the near end, as `nextEntry` does.
    pub fn pdp_arrow(&mut self, up: bool) -> bool {
        if !self.pdp_list() {
            return false;
        }
        let len = pdp_entries().len();
        let row = match self.pdp_row {
            None if up => len - 1,
            None => 0,
            Some(row) if up => row.saturating_sub(1),
            Some(row) => (row + 1).min(len - 1),
        };
        self.pdp_row = Some(row);
        true
    }

    /// The click just taken was on a product-page row, so the keyboard focus moves to the
    /// list (`AbstractSelectionList.mouseClicked` → `setFocused`).
    pub fn take_list_click(&mut self) -> bool {
        std::mem::take(&mut self.list_clicked)
    }

    /// `AbstractScrollArea.mouseScrolled` over the product page's list, the template and
    /// upload lists.
    pub fn wheel(&mut self, delta: f32, cursor: (f32, f32), (w, h): (f32, f32)) {
        if self.subscreen.overlay_task().is_some() {
            return;
        }
        if self.wheel_players(delta, cursor, (w, h)) {
            return;
        }
        if let SubScreen::AddRealm {
            scroll, content, ..
        } = &mut self.subscreen
        {
            // The PdpList fills 44..h-33; `AbstractScrollArea.defaultSettings` scrolls
            // it by `entryHeight / 2` = 22.
            let (top, bottom) = (44.0, h - 33.0);
            if cursor.1 < top || cursor.1 >= bottom {
                return;
            }
            scroll.wheel(delta, 22.0, top, bottom, content.get());
            return;
        }
        // `RealmsSettingsTab`'s `ScrollableLayout`: the column scrolls when it is taller
        // than the tab area (`setMaxHeight(getContentHeight())`).
        if let SubScreen::Configure {
            tab: ConfigureTab::Settings,
            tier,
            ..
        } = &self.subscreen
        {
            let content = settings_rows(matches!(tier, Some(Ok(_)))).1;
            let (top, bottom) = (24.0, h - 33.0);
            if cursor.1 >= top && cursor.1 < bottom {
                self.settings_scroll
                    .wheel(delta, 10.0, top, bottom, content);
            }
            return;
        }
        // `ObjectSelectionList` scrolls: the server list and the pending invites too.
        let scrolled = match &self.subscreen {
            SubScreen::Main => {
                let footer_h = main_footer_h(self.layout_state());
                let (top, bottom) = (HEADER_HEIGHT, h - footer_h);
                let notice = if self.notice().is_some() {
                    self.notice_height.get()
                } else {
                    0.0
                };
                Some((
                    top,
                    bottom,
                    notice + self.servers().len() as f32 * ROW_HEIGHT,
                    ROW_HEIGHT,
                ))
            }
            SubScreen::PendingInvites { invites, .. } => Some((
                33.0,
                h - 33.0,
                invites
                    .as_ref()
                    .and_then(|i| i.as_ref().ok())
                    .map_or(0.0, |list| list.len() as f32)
                    * ROW_HEIGHT,
                ROW_HEIGHT,
            )),
            SubScreen::RegionPreference { regions, .. } => Some((
                33.0,
                h - 33.0,
                region_rows(regions).len() as f32 * 16.0,
                16.0,
            )),
            // `RealmsBackupScreen` / `RealmsBackupInfoScreen`: 36-tall rows from 33.
            SubScreen::Backups {
                backups: Some(Ok(list)),
                ..
            } => Some((33.0, h - 33.0, list.len() as f32 * ROW_HEIGHT, ROW_HEIGHT)),
            SubScreen::BackupInfo { backup, .. } => {
                Some((33.0, h - 33.0, backup.change_list.len() as f32 * 36.0, 36.0))
            }
            _ => None,
        };
        if let Some((top, bottom, content, height)) = scrolled
            && cursor.1 >= top
            && cursor.1 < bottom
        {
            match &mut self.subscreen {
                SubScreen::Main => {
                    self.main_scroll
                        .wheel(delta, height / 2.0, top, bottom, content);
                }
                SubScreen::PendingInvites { scroll, .. } => {
                    scroll.wheel(delta, height / 2.0, top, bottom, content);
                }
                SubScreen::RegionPreference { scroll, .. } => {
                    scroll.wheel(delta, height / 2.0, top, bottom, content);
                }
                _ => {}
            }
            return;
        }
        let (top, bottom, content, height) = match &self.subscreen {
            SubScreen::TemplateList {
                group, templates, ..
            } => (
                if group.is_none() { 59.0 } else { 33.0 },
                h - 33.0,
                templates.len() as f32 * TEMPLATE_ROW,
                TEMPLATE_ROW,
            ),
            SubScreen::UploadSelect { worlds, query, .. } => {
                // The draw's rows run from the 33-tall header to the 33-tall footer.
                (
                    33.0,
                    h - 33.0,
                    worlds
                        .iter()
                        .filter(|world| upload_matches(world, query))
                        .count() as f32
                        * ROW_HEIGHT,
                    ROW_HEIGHT,
                )
            }
            _ => return,
        };
        if cursor.1 < top || cursor.1 >= bottom {
            return;
        }
        match &mut self.subscreen {
            SubScreen::TemplateList { scroll, .. }
            | SubScreen::UploadSelect { scroll, .. }
            | SubScreen::Backups { scroll, .. }
            | SubScreen::BackupInfo { scroll, .. } => {
                scroll.wheel(delta, height / 2.0, top, bottom, content);
            }
            _ => {}
        }
    }

    pub fn buttons(&self, w: f32, h: f32) -> Buttons {
        let layout = Layout::new(w, h);
        if let Some(task) = self.subscreen.overlay_task() {
            return task.buttons(layout);
        }
        match &self.subscreen {
            SubScreen::Connecting { .. } => TaskScreen::Connecting.buttons(layout),
            SubScreen::JoinCode { code, job, .. } => self.buttons_join_code(layout, code, job),
            SubScreen::PendingInvites {
                invites,
                job,
                scroll,
                ..
            } => self.buttons_pending_invites(layout, invites, job, scroll),
            SubScreen::Configure {
                server,
                tab,
                subscription,
                detail,
                tier,
                deleting,
                job,
                ..
            } => self.buttons_configure(
                layout,
                configure::ConfigureControls {
                    server,
                    tab,
                    subscription,
                    detail,
                    tier,
                    deleting,
                    job,
                },
            ),
            SubScreen::RegionPreference { selected, .. } => {
                self.buttons_region_preference(layout, selected)
            }
            SubScreen::SlotOptions {
                server,
                slot,
                difficulty,
                game_mode,
                force_game_mode,
                job,
                ..
            } => self.buttons_slot_options(
                layout,
                options::SlotOptionsControls {
                    server,
                    slot,
                    difficulty,
                    game_mode,
                    force_game_mode,
                    job,
                },
            ),
            SubScreen::Backups { backups, .. } => self.buttons_backups(layout, backups),
            SubScreen::DownloadLatest { done, .. } => self.buttons_download_latest(layout, done),
            SubScreen::BackupInfo { .. } => self.buttons_backup_info(layout),
            SubScreen::InviteCodes {
                codes,
                list_job,
                job,
                selected,
                ..
            } => self.buttons_invite_codes(layout, codes, list_job, job, selected),
            SubScreen::EditCode { active, job, .. } => self.buttons_edit_code(layout, active, job),
            SubScreen::Invite { job, .. } => self.buttons_invite(layout, job),
            SubScreen::AddRealm { trial, .. } => self.buttons_add_realm(layout, trial),
            SubScreen::Error { .. } => self.buttons_error(layout),
            SubScreen::Terms { .. } => self.buttons_terms(layout),
            SubScreen::ResetWorld { .. } => self.buttons_reset_world(layout),
            SubScreen::TemplateList {
                templates,
                selected,
                ..
            } => self.buttons_template_list(layout, templates, selected),
            SubScreen::CreateRealm { name, .. } => self.buttons_create_realm(layout, name),
            SubScreen::UploadSelect {
                worlds,
                selected,
                query,
                ..
            } => self.buttons_upload_select(layout, worlds, selected, query),
            SubScreen::Uploading { progress, done, .. } => {
                self.buttons_uploading(layout, progress, done)
            }
            SubScreen::CreateWorldUpload { .. } => self.buttons_create_world_upload(layout),
            SubScreen::Main => self.buttons_main(layout),
            SubScreen::Popup(popup) => self.buttons_popup(layout, popup),
        }
    }

    pub fn draw(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        caret: &mut crate::ui::Caret,
        focused_at: Instant,
        cursor: (f32, f32),
        w: f32,
        h: f32,
        list_focused: bool,
        phases: &mut dyn FnMut(crate::screen_draw::RenderPhase, &mut HudBatch),
    ) {
        let (w, h) = (w.ceil(), h.ceil());
        crate::ui::menu_background(batch, atlas, 0.0, 0.0, w, h, false);
        // Popup underlays and the configure tab strip are part of the active
        // screen's background; report only after their final background paint.
        match &self.subscreen {
            SubScreen::Configure { .. } => {}
            SubScreen::Popup(popup)
                if !matches!(popup, Popup::Uninvite { .. } | Popup::OpenLink { .. }) => {}
            _ => phases(crate::screen_draw::RenderPhase::Background, batch),
        }

        let frame = DrawFrame {
            layout: Layout::new(w, h),
            batch,
            atlas,
            caret,
            focused_at,
            cursor,
            list_focused,
            phases,
        };
        if let Some(task) = self.subscreen.overlay_task() {
            return task.draw(frame);
        }
        match &self.subscreen {
            SubScreen::Main => self.draw_main(
                frame.batch,
                frame.atlas,
                frame.cursor,
                w,
                h,
                frame.list_focused,
            ),
            SubScreen::Connecting { .. } => TaskScreen::Connecting.draw(frame),
            SubScreen::JoinCode { code, error, job } => {
                self.draw_join_code(frame, code, error, job)
            }
            SubScreen::PendingInvites {
                invites,
                scroll,
                selected: selected_row,
                ..
            } => self.draw_pending_invites(frame, invites, scroll, selected_row),
            SubScreen::Backups {
                server,
                backups,
                selected,
                scroll,
                ..
            } => self.draw_backups(frame, server, backups, selected, scroll),
            SubScreen::DownloadLatest {
                progress,
                job,
                error,
                done,
                started,
                speed,
                world_name,
                ..
            } => self.draw_download_latest(
                frame,
                backups::DownloadLatestContent {
                    progress,
                    job,
                    error,
                    done,
                    started,
                    speed,
                    world_name,
                },
            ),
            SubScreen::BackupInfo { backup, scroll, .. } => {
                self.draw_backup_info(frame, backup, scroll)
            }
            SubScreen::Configure {
                server,
                tab,
                subscription,
                detail,
                settings,
                tier,
                regions,
                saving,
                deleting,
                error,
                job,
                ..
            } => self.draw_configure(
                frame,
                configure::ConfigureContent {
                    server,
                    tab,
                    subscription,
                    detail,
                    settings,
                    tier,
                    regions,
                    saving,
                    deleting,
                    error,
                    job,
                },
            ),
            SubScreen::RegionPreference {
                regions,
                selected,
                scroll,
                ..
            } => self.draw_region_preference(frame, regions, selected, scroll),
            SubScreen::SlotOptions {
                server,
                name,
                spawn_protection,
                error,
                ..
            } => self.draw_slot_options(frame, server, name, spawn_protection, error),
            SubScreen::InviteCodes {
                codes,
                error,
                selected,
                ..
            } => self.draw_invite_codes(frame, codes, error, selected),
            SubScreen::EditCode {
                code,
                active,
                expiration,
                job,
                error,
                ..
            } => self.draw_edit_code(frame, code, active, expiration, job, error),
            SubScreen::Invite {
                name, job, error, ..
            } => self.draw_invite(frame, name, job, error),
            SubScreen::AddRealm {
                scroll,
                content,
                rows: row_rects,
                trial,
                ..
            } => self.draw_add_realm(frame, scroll, content, row_rects, trial),
            SubScreen::Error { title, detail, .. } => self.draw_error(frame, title, detail),
            SubScreen::Terms { .. } => self.draw_terms(frame),
            SubScreen::ResetWorld { kind, error, .. } => self.draw_reset_world(frame, kind, error),
            SubScreen::TemplateList {
                group,
                templates,
                selected,
                scroll,
                job,
                icons,
                error,
                ..
            } => self.draw_template_list(
                frame,
                creation::TemplateListContent {
                    group,
                    templates,
                    selected,
                    scroll,
                    job,
                    icons,
                    error,
                },
            ),
            SubScreen::CreateRealm {
                name,
                description,
                on_description,
                error,
                ..
            } => self.draw_create_realm(frame, name, description, on_description, error),
            SubScreen::UploadSelect {
                worlds,
                selected,
                scroll,
                query,
                ..
            } => self.draw_upload_select(frame, worlds, selected, scroll, query),
            SubScreen::Uploading {
                world,
                progress,
                error,
                done,
                started,
                ..
            } => self.draw_uploading(frame, world, progress, error, done, started),
            SubScreen::CreateWorldUpload { .. } => self.draw_create_world_upload(frame),
            SubScreen::Popup(popup) => self.draw_popup(frame, popup),
        }
    }

    /// `Entry.extractRealmStatus`'s tooltip: the hovered status light names the Realm's
    /// state. Drawn after the buttons, so nothing covers it (as `MultiplayerScreen`'s).
    pub fn draw_tooltip(
        &self,
        atlas: &HudAtlas,
        batch: &mut HudBatch,
        cursor: (f32, f32),
        (w, h): (f32, f32),
    ) {
        // `RealmsHeader.setPendingInvites`/`setNews` tooltips, and
        // `RealmsMainScreen.updateButtonStates`' closed-Realm Play hint. Both screens
        // share the header; only the list has the Play button.
        if matches!(self.subscreen, SubScreen::Main | SubScreen::AddRealm { .. }) {
            let cx = (w / 2.0).floor();
            let invite = [cx + 110.0, 12.0, 20.0, 20.0];
            let news = [cx + 134.0, 12.0, 20.0, 20.0];
            if crate::ui::hovered(cursor, invite[0], invite[1], 20.0, 20.0) {
                let key = if self.pending_invites == 0 {
                    "mco.invites.nopending"
                } else {
                    "mco.invites.pending"
                };
                crate::ui::tooltip(batch, atlas, &[Text::translate(key, &[])], cursor);
            } else if crate::ui::hovered(cursor, news[0], news[1], 20.0, 20.0) {
                crate::ui::tooltip(batch, atlas, &[Text::translate("mco.news", &[])], cursor);
            }
            if matches!(self.subscreen, SubScreen::Main)
                && self.layout_state() == LayoutState::List
                && crate::ui::hovered(cursor, cx - 154.0, h - 55.0, 100.0, 20.0)
                && self
                    .selected_server()
                    .is_some_and(|server| server.state == "CLOSED" && !server.expired)
            {
                crate::ui::tooltip(
                    batch,
                    atlas,
                    &[Text::translate("mco.play.button.realm.closed", &[])],
                    cursor,
                );
            }
        }
        // `RealmsSettingsTab`'s widget tooltips (`nameEdit.setTooltip`, the distance
        // options' `cachedConstantTooltip`) and `setTabTooltip(3, ...)`: drawn last, so
        // the scrollbar and the widgets cannot cover them.
        if let SubScreen::Configure {
            server,
            tab: ConfigureTab::Settings,
            settings: Some(draft),
            tier,
            ..
        } = &self.subscreen
        {
            let (bar_x, tab_w) = tab_geometry(w);
            if server.expired
                && crate::ui::hovered(cursor, bar_x + 3.0 * tab_w, 0.0, tab_w, TAB_HEIGHT)
            {
                crate::ui::tooltip(
                    batch,
                    atlas,
                    &[Text::translate("mco.configure.world.settings.expired", &[])],
                    cursor,
                );
            }
            let layout = SettingsLayout::new(
                w,
                h,
                matches!(tier, Some(Ok(_))),
                self.settings_scroll.amount,
            );
            let left = layout.left;
            let widget_y = |row| layout.widget_y(row);
            let visible = |y| layout.visible(y);
            let name_y = widget_y(0);
            if !realm_name_valid(&draft.name)
                && visible(name_y)
                && crate::ui::hovered(cursor, left, name_y, 212.0, SETTINGS_WIDGET_HEIGHT)
            {
                crate::ui::tooltip(
                    batch,
                    atlas,
                    &[Text::translate(
                        "mco.configure.world.name.validation.whitespace",
                        &[],
                    )],
                    cursor,
                );
            } else if let Some(Ok(config)) = tier.as_ref() {
                for (row, range, picked, key) in [
                    (
                        2,
                        config.render_distance.as_ref(),
                        draft.render_distance,
                        "mco.configure.world.renderDistance.tooltip",
                    ),
                    (
                        3,
                        config.sim_distance.as_ref(),
                        draft.simulation_distance,
                        "mco.configure.world.simulationDistance.tooltip",
                    ),
                ] {
                    if range.is_none() || picked.is_none() {
                        continue;
                    }
                    let y = widget_y(row);
                    if visible(y)
                        && crate::ui::hovered(cursor, left, y, 212.0, SETTINGS_WIDGET_HEIGHT)
                    {
                        crate::ui::tooltip(batch, atlas, &[Text::translate(key, &[])], cursor);
                        break;
                    }
                }
            }
        }
        // The list's own tooltips only on the list: another screen's widgets may sit over
        // the rows' coordinates.
        if !matches!(self.subscreen, SubScreen::Main) {
            return;
        }
        let servers = match &self.state {
            FetchState::Loaded(servers) if !servers.is_empty() => servers,
            _ => return,
        };
        let footer_h = main_footer_h(self.layout_state());
        let (top, bottom) = (HEADER_HEIGHT, h - footer_h);
        let rx = ((w - ROW_WIDTH) / 2.0).floor();
        let amount = self.main_scroll.amount;
        let notice = if self.notice().is_some() {
            self.notice_height.get()
        } else {
            0.0
        };
        let me = session().map(|s| s.uuid);
        for (i, server) in servers.iter().enumerate() {
            if server.state == "UNINITIALIZED" {
                continue;
            }
            let y = top + 2.0 + notice + i as f32 * ROW_HEIGHT - amount;
            if y + ROW_HEIGHT <= top || y >= bottom {
                continue;
            }
            // `extractOnlinePlayers`: the faces' strip takes the tooltip before the
            // status light does (it answers true and returns).
            if let Some(players) = self.live_players.get(&server.id)
                && !players.is_empty()
            {
                let count = players.len() as f32;
                let width = 9.0 * count + 3.0 * (count - 1.0);
                let start = rx + ROW_WIDTH - 21.0 - width;
                if cursor.0 >= start
                    && cursor.0 <= start + width
                    && cursor.1 >= y + ROW_HEIGHT - 13.0
                    && cursor.1 <= y + ROW_HEIGHT - 4.0
                {
                    crate::ui::tooltip(
                        batch,
                        atlas,
                        &[Text::translate("mco.onlinePlayers", &[])],
                        cursor,
                    );
                    break;
                }
            }
            let light = [rx + ROW_WIDTH - 17.0, y + 2.0, 10.0, 28.0];
            if cursor.0 < light[0]
                || cursor.0 >= light[0] + light[2]
                || cursor.1 < light[1]
                || cursor.1 >= light[1] + light[3]
            {
                continue;
            }
            // The light's priority order decides the text: expired, closed, the owner's
            // Realm with under a week left, or open.
            let self_owned = me.is_some_and(|me| server.owned_by(me));
            let text = if server.expired {
                Some(Text::translate("mco.selectServer.expired", &[]))
            } else if server.state == "CLOSED" {
                Some(Text::translate("mco.selectServer.closed", &[]))
            } else if self_owned && server.days_left < 7 {
                Some(if server.days_left <= 0 {
                    Text::translate("mco.selectServer.expires.soon", &[])
                } else if server.days_left == 1 {
                    Text::translate("mco.selectServer.expires.day", &[])
                } else {
                    Text::translate(
                        "mco.selectServer.expires.days",
                        &[Text::literal(server.days_left.to_string())],
                    )
                })
            } else if server.is_open() {
                Some(Text::translate("mco.selectServer.open", &[]))
            } else {
                None
            };
            if let Some(text) = text {
                crate::ui::tooltip(batch, atlas, &[text], cursor);
            }
            break;
        }
    }
}

fn loading_dots() -> &'static str {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    ["O o o", "o O o", "o o O", "o O o"][(millis / 300 % 4) as usize]
}

/// `Entry.extractClampedString`: the string cut to `max` pixels — vanilla cuts with
/// `plainSubstrByWidth` into the space `width("... ")` leaves and appends the dots.
fn clamp_text(atlas: &HudAtlas, text: &str, max: f32) -> String {
    if max <= 0.0 || HudBatch::text_width(atlas, text) <= max {
        return text.to_owned();
    }
    let room = max - HudBatch::text_width(atlas, "... ");
    let mut cut = String::new();
    for ch in text.chars() {
        let mut candidate = cut.clone();
        candidate.push(ch);
        if HudBatch::text_width(atlas, &candidate) > room {
            break;
        }
        cut = candidate;
    }
    format!("{cut}...")
}

/// `RealmsScreen.realmsLogo`: `ImageWidget.texture(128, 34, LOGO_LOCATION, 128, 64)` —
/// the top half of `textures/gui/title/realms.png` at 128×34.
fn realms_logo(batch: &mut HudBatch, atlas: &HudAtlas, cx: f32, y: f32) {
    batch.sprite_region(
        atlas,
        "gui/title/realms",
        [cx - 64.0, y, 128.0, 34.0],
        128.0,
        64.0,
    );
}

/// `RealmsMainScreen.updateLayout`'s footer height: the two-row grid (44) plus its 22
/// of padding when the list shows, the single row's 20 otherwise. `FrameLayout` centres
/// the grid, so the rows sit 11 into the area - LIST at h-55/h-31, otherwise h-31.
fn main_footer_h(state: LayoutState) -> f32 {
    if state == LayoutState::List {
        66.0
    } else {
        42.0
    }
}

/// `RealmsLongRunningMcoTaskScreen`'s centered stack (`FrameLayout.centerInRectangle`):
/// the logo 34 tall, the 28-tall `LoadingDotsWidget` with 10 above and 30 below
/// (`paddingTop(10).paddingBottom(30)`), then the 150×20 Cancel button — 122 in all.
fn task_stack_top((_, h): (f32, f32)) -> f32 {
    ((h - 122.0) / 2.0).floor()
}

#[cfg(test)]
mod tests;
