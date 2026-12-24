//! Capabilities whose handler trait a mod defines, across native and wasm mods
//! (horizon-rust/horizon#27537; `docs/design/mod-api/mod-extensions.md`, "Capabilities across
//! targets"). A trait marked `#[mod_api::extension]` gets an [`Extension`] form, and a key made
//! with `CapabilityKey::extension` (or the item or entity form) keeps each provider twice: as
//! itself, which a mod on its own target and in its own wasm group calls directly, and as a
//! crossing provider ([`BlockExtensionProvider`] and its item and entity forms) whose handlers
//! answer encoded calls ([`ExtensionHandler`]). A mod on the other target, or in another wasm
//! group, takes the crossing form and calls the handler through the macro's proxy.
use super::*;
use crate::wire::{Reader, Wire, WireError, Writer};
use std::any::TypeId;

/// A capability handler trait marked `#[mod_api::extension]`, which a capability's providers
/// answer across native and wasm mods. The macro implements it for `dyn Trait`; a mod doesn't.
pub trait Extension: Send + Sync + 'static {
    /// The trait's name, for messages.
    const NAME: &'static str;
    /// What makes two copies of the trait one: its name, each method's name, and the Wire
    /// layout of each argument and answer, in order.
    fn identity() -> u64;
    /// `handler`, a handler on the other side, as the trait: each method is an encoded call.
    fn proxy(handler: Box<dyn ExtensionHandler>) -> Box<Self>;
    /// Makes call `method`, with its encoded `args`, on `handler` and answers its encoded
    /// answer; an empty answer for a call it can't decode, which the proxy reads as unanswered
    /// ([`extension_unanswered`]).
    fn serve(handler: &Self, host: &mut dyn ServerHost, method: u32, args: &[u8]) -> Vec<u8>;
}

/// What a proxy's call answers when the other side didn't complete it (its mod stopped, or it
/// answered nothing it could read), `call` naming the trait and method.
///
/// Outside a transaction, the answer type's default: nothing the provider wrote can be undone
/// then, and the caller goes on as with a handler that did nothing. In an open transaction, a
/// panic: as a handler's own panic would on one side, it unwinds through `host.transaction`,
/// which aborts, so nothing the provider wrote before it stopped is committed by a caller that
/// took the default for a no-op.
// hidden: called by the code `#[mod_api::extension]` writes.
#[doc(hidden)]
#[track_caller]
pub fn extension_unanswered<T: Default>(host: &mut dyn ServerHost, call: &str) -> T {
    if host.transaction_lifecycle() == crate::TransactionLifecycle::Open {
        panic!(
            "{call} wasn't answered: the mod providing it stopped. The open transaction is \
             aborted, so nothing it wrote is kept"
        );
    }
    T::default()
}

/// A handler of an [`Extension`] trait as it crosses between native and wasm mods: each call is
/// the method's index and its encoded arguments, and answers the encoded answer. Only the
/// generated proxies call it.
pub trait ExtensionHandler: Send + Sync {
    /// Makes call `method` with the encoded `args` and answers its encoded answer.
    fn call(&self, host: &mut dyn ServerHost, method: u32, args: &[u8]) -> Vec<u8>;
}
crate::wire::wire_handlers::handler!(dyn ExtensionHandler, "ExtensionHandler");

/// A block or block entity provider of an [`Extension`] capability as it crosses.
pub trait BlockExtensionProvider: Send + Sync {
    /// The handler for the block or block entity at `at`, or none.
    fn provide(
        &self,
        host: &mut dyn ServerHost,
        at: BlockSide,
    ) -> Option<Box<dyn ExtensionHandler>>;
}
crate::wire::wire_handlers::handler!(dyn BlockExtensionProvider, "BlockExtensionProvider");

/// An item provider of an [`Extension`] capability as it crosses.
pub trait ItemExtensionProvider: Send + Sync {
    /// The handler for the stack at `at`, or none.
    fn provide(
        &self,
        host: &mut dyn ServerHost,
        at: &ItemPlace,
    ) -> Option<Box<dyn ExtensionHandler>>;
}
crate::wire::wire_handlers::handler!(dyn ItemExtensionProvider, "ItemExtensionProvider");

/// An entity provider of an [`Extension`] capability as it crosses: the lookup's context comes
/// encoded.
pub trait EntityExtensionProvider: Send + Sync {
    /// The handler for `entity`, asked with the encoded `context`, or none.
    fn provide(
        &self,
        host: &mut dyn ServerHost,
        entity: EntityRef,
        context: &[u8],
    ) -> Option<Box<dyn ExtensionHandler>>;
}
crate::wire::wire_handlers::handler!(dyn EntityExtensionProvider, "EntityExtensionProvider");

/// How an extension key's provider `L` (`Arc<dyn BlockCapabilityProvider<T>>`) becomes its
/// crossing form `C` and back.
// hidden: kept by an extension capability key; built by its `extension` constructor
// exhaustive: its fields are private, so mods cannot build or destructure it
// no wire: process-local conversion functions of a capability key.
#[doc(hidden)]
pub struct Crossing<L, C: ?Sized + 'static> {
    pub(crate) name: &'static str,
    pub(crate) identity: fn() -> u64,
    pub(crate) out: fn(L) -> Arc<C>,
    pub(crate) back: fn(Arc<C>) -> L,
}

impl<L, C: ?Sized> Clone for Crossing<L, C> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<L, C: ?Sized> Copy for Crossing<L, C> {}

/// A block key's crossing.
pub(crate) type BlockCrossing<T> =
    Crossing<Arc<dyn BlockCapabilityProvider<T>>, dyn BlockExtensionProvider>;
/// An item key's crossing.
pub(crate) type ItemCrossing<T> =
    Crossing<Arc<dyn crate::ItemCapabilityProvider<T>>, dyn ItemExtensionProvider>;
/// An entity key's crossing.
pub(crate) type EntityCrossing<T, C> =
    Crossing<Arc<dyn crate::EntityCapabilityProvider<T, C>>, dyn EntityExtensionProvider>;

/// A handler of `T` answering encoded calls.
struct Served<T: ?Sized>(Box<T>);
impl<T: ?Sized + Extension> ExtensionHandler for Served<T> {
    fn call(&self, host: &mut dyn ServerHost, method: u32, args: &[u8]) -> Vec<u8> {
        T::serve(&self.0, host, method, args)
    }
}
fn served<T: ?Sized + Extension>(handler: Box<T>) -> Box<dyn ExtensionHandler> {
    Box::new(Served(handler))
}

struct BlockOut<T: ?Sized>(Arc<dyn BlockCapabilityProvider<T>>);
impl<T: ?Sized + Extension> BlockExtensionProvider for BlockOut<T> {
    fn provide(
        &self,
        host: &mut dyn ServerHost,
        at: BlockSide,
    ) -> Option<Box<dyn ExtensionHandler>> {
        self.0.provide(host, at).map(served)
    }
}
struct BlockBack<T: ?Sized>(Arc<dyn BlockExtensionProvider>, PhantomData<fn() -> Box<T>>);
impl<T: ?Sized + Extension> BlockCapabilityProvider<T> for BlockBack<T> {
    fn provide(&self, host: &mut dyn ServerHost, at: BlockSide) -> Option<Box<T>> {
        self.0.provide(host, at).map(T::proxy)
    }
}

struct ItemOut<T: ?Sized>(Arc<dyn crate::ItemCapabilityProvider<T>>);
impl<T: ?Sized + Extension> ItemExtensionProvider for ItemOut<T> {
    fn provide(
        &self,
        host: &mut dyn ServerHost,
        at: &ItemPlace,
    ) -> Option<Box<dyn ExtensionHandler>> {
        self.0.provide(host, at).map(served)
    }
}
struct ItemBack<T: ?Sized>(Arc<dyn ItemExtensionProvider>, PhantomData<fn() -> Box<T>>);
impl<T: ?Sized + Extension> crate::ItemCapabilityProvider<T> for ItemBack<T> {
    fn provide(&self, host: &mut dyn ServerHost, at: &ItemPlace) -> Option<Box<T>> {
        self.0.provide(host, at).map(T::proxy)
    }
}

struct EntityOut<T: ?Sized, C>(Arc<dyn crate::EntityCapabilityProvider<T, C>>);
impl<T: ?Sized + Extension, C: Wire + 'static> EntityExtensionProvider for EntityOut<T, C> {
    fn provide(
        &self,
        host: &mut dyn ServerHost,
        entity: EntityRef,
        context: &[u8],
    ) -> Option<Box<dyn ExtensionHandler>> {
        let context = Reader::decode(context).ok()?;
        self.0.provide(host, entity, context).map(served)
    }
}
struct EntityBack<T: ?Sized, C>(
    Arc<dyn EntityExtensionProvider>,
    PhantomData<fn(C) -> Box<T>>,
);
impl<T: ?Sized + Extension, C: Wire + 'static> crate::EntityCapabilityProvider<T, C>
    for EntityBack<T, C>
{
    fn provide(&self, host: &mut dyn ServerHost, entity: EntityRef, context: C) -> Option<Box<T>> {
        let mut args = Writer::new();
        args.put_owned(context);
        self.0.provide(host, entity, args.bytes()).map(T::proxy)
    }
}

impl<T: ?Sized + Extension> BlockCrossing<T> {
    pub(crate) const fn block() -> Self {
        Self {
            name: T::NAME,
            identity: T::identity,
            out: |provider| Arc::new(BlockOut(provider)),
            back: |provider| Arc::new(BlockBack(provider, PhantomData)),
        }
    }
}
impl<T: ?Sized + Extension> ItemCrossing<T> {
    pub(crate) const fn item() -> Self {
        Self {
            name: T::NAME,
            identity: T::identity,
            out: |provider| Arc::new(ItemOut(provider)),
            back: |provider| Arc::new(ItemBack(provider, PhantomData)),
        }
    }
}
/// An entity extension key's identity: its trait's, with its context's layout, so two keys whose
/// contexts encode differently (`i32` and `u32`) are two capabilities.
fn entity_identity<T: ?Sized + Extension, C: Wire>() -> u64 {
    crate::wire::layout_mix(T::identity(), C::layout(&mut Vec::new()))
}

impl<T: ?Sized + Extension, C: Wire + 'static> EntityCrossing<T, C> {
    pub(crate) const fn entity() -> Self {
        Self {
            name: T::NAME,
            identity: entity_identity::<T, C>,
            out: |provider| Arc::new(EntityOut(provider)),
            back: |provider| Arc::new(EntityBack(provider, PhantomData)),
        }
    }
}

/// A provider registered with an extension key, as the providers table keeps it: as itself, for
/// mods on its own side, and in its crossing form `C`, for the others.
// hidden: the registrar's provider of an extension capability, not part of the mod surface
// exhaustive: its fields are private, so mods cannot build or destructure it
// no wire: one hand-written codec per provider kind (`extension_provider_codec!`), carrying the trait's identity and both provider resources.
#[doc(hidden)]
pub struct ExtensionProvider<C: ?Sized + 'static> {
    pub(crate) name: Arc<str>,
    pub(crate) identity: u64,
    /// The provider as itself (`Arc<dyn BlockCapabilityProvider<T>>`), boxed: on the other
    /// target, or in another wasm group, the [`Unsupported`](crate::wire::Unsupported) marker.
    pub(crate) local: Arc<dyn Any + Send + Sync>,
    pub(crate) crossing: Arc<C>,
    /// The crossing form as each asker's `L`, made at its first lookup: one per concrete `L`,
    /// since two copies of the trait are two Rust types of one identity.
    pub(crate) adapted: Arc<Adapters>,
}

/// The crossing form adapted to each asker's provider type: an append-only chain, so a lookup
/// borrows its adapter for as long as the provider lives, and a new type is added without a lock.
#[derive(Default)]
pub(crate) struct Adapters(OnceLock<Box<Adapter>>);
struct Adapter {
    kind: TypeId,
    value: Box<dyn Any + Send + Sync>,
    next: Adapters,
}

impl Adapters {
    /// The adapter of type `L`, made with `make` if none is yet.
    fn get_or_make<L: Send + Sync + 'static>(&self, make: impl FnOnce() -> L) -> Option<&L> {
        let mut make = Some(make);
        let mut slot = self;
        loop {
            let adapter = slot.0.get_or_init(|| {
                Box::new(Adapter {
                    kind: TypeId::of::<L>(),
                    value: Box::new(make.take().expect("made once")()),
                    next: Adapters::default(),
                })
            });
            if adapter.kind == TypeId::of::<L>() {
                return adapter.value.downcast_ref();
            }
            slot = &adapter.next;
        }
    }
}

impl<C: ?Sized> Clone for ExtensionProvider<C> {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            identity: self.identity,
            local: self.local.clone(),
            crossing: self.crossing.clone(),
            adapted: self.adapted.clone(),
        }
    }
}

impl<C: ?Sized> ExtensionProvider<C> {
    fn new<L: Clone + Send + Sync + 'static>(local: &L, crossing: &Crossing<L, C>) -> Self {
        Self {
            name: crossing.name.into(),
            identity: (crossing.identity)(),
            local: Arc::new(local.clone()),
            crossing: (crossing.out)(local.clone()),
            adapted: Arc::default(),
        }
    }
    /// The handler type it answers with, as the registrar compares them: two copies of one
    /// trait are one, by identity.
    pub(crate) fn handler(&self) -> Arc<str> {
        format!("extension {}#{:016x}", self.name, self.identity).into()
    }
    /// It as the asker's provider `L`: itself on its own side, else, when the asker's key is an
    /// extension key of the same identity, its crossing form adapted.
    pub(crate) fn get<L: Send + Sync + 'static>(
        &self,
        crossing: Option<&Crossing<L, C>>,
    ) -> Option<&L> {
        if let Some(local) = self.local.downcast_ref::<L>() {
            return Some(local);
        }
        let crossing = crossing?;
        if (crossing.identity)() != self.identity {
            warn_identity(&self.name, crossing.name);
            return None;
        }
        self.adapted
            .get_or_make(|| (crossing.back)(self.crossing.clone()))
    }
}

/// A lookup passed over a provider of another version of its extension trait: warned once per
/// pair of names.
#[cold]
fn warn_identity(provider: &str, asked: &str) {
    static WARNED: std::sync::Mutex<Option<HashSet<(String, String)>>> =
        std::sync::Mutex::new(None);
    let mut warned = WARNED.lock().unwrap_or_else(|e| e.into_inner());
    if warned
        .get_or_insert_with(HashSet::new)
        .insert((provider.to_owned(), asked.to_owned()))
    {
        log::warn!(
            "a lookup of extension capability trait {asked} passed over a provider of {provider}: \
             the two mods were built with different versions of the trait (rebuild both)"
        );
    }
}

/// The codec of a provider of each kind as it crosses: its trait's name and identity, the
/// provider as itself (an erased resource another side or group can't take) and its crossing
/// form. One per kind, so each belongs to its provider type and no published call's hash moves.
macro_rules! extension_provider_codec {
    ($provider:ident) => {
        impl Wire for ExtensionProvider<dyn $provider> {
            const LAYOUT_SEED: u64 = crate::wire::layout_name(concat!(
                "ExtensionProvider<dyn ",
                stringify!($provider),
                ">"
            ));
            const MIN: usize = <String as Wire>::MIN
                + <u64 as Wire>::MIN
                + <Arc<dyn Any + Send + Sync> as Wire>::MIN
                + <Arc<dyn $provider> as Wire>::MIN;
            fn layout(visiting: &mut Vec<&'static str>) -> u64 {
                let mut layout = Self::LAYOUT_SEED;
                for child in [
                    <String as Wire>::layout(visiting),
                    <u64 as Wire>::layout(visiting),
                    <Arc<dyn Any + Send + Sync> as Wire>::layout(visiting),
                    <Arc<dyn $provider> as Wire>::layout(visiting),
                ] {
                    layout = crate::wire::layout_mix(layout, child);
                }
                layout
            }
            fn put(&self, out: &mut Writer) {
                out.put_str(&self.name);
                out.put(&self.identity);
                out.put(&self.local);
                out.put(&self.crossing);
            }
            fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
                Ok(Self {
                    name: input.take::<String>()?.into(),
                    identity: input.take()?,
                    local: input.take()?,
                    crossing: input.take()?,
                    adapted: Arc::default(),
                })
            }
        }
    };
}
extension_provider_codec!(BlockExtensionProvider);
extension_provider_codec!(ItemExtensionProvider);
extension_provider_codec!(EntityExtensionProvider);

/// The provider `of` as an extension key with `crossing` keeps it: in both forms. Any other
/// key's, as it is. And a lookup of a provider by its key.
macro_rules! crossing_of {
    ($of:ident, $provider:ty, [$($params:tt)*], $crossing:ty, $key:ty) => {
        impl $of {
            // hidden: registration plumbing the registrar methods and the boundary tests call
            /// It as a provider registered with an extension key's `crossing` is kept.
            #[doc(hidden)]
            pub fn crossing<$($params)*>(self, crossing: Option<&$crossing>) -> Self {
                let (Some(crossing), Self::Own(own)) = (crossing, &self) else {
                    return self;
                };
                match own.provider.downcast_ref::<Arc<$provider>>() {
                    Some(local) => Self::Extension(ExtensionProvider::new(local, crossing)),
                    None => self,
                }
            }
            // hidden: registration plumbing the boundary tests call
            /// It as a provider registered with `key` is kept.
            #[doc(hidden)]
            pub fn registered<$($params)*>(self, key: &$key) -> Self {
                self.crossing(key.crossing.as_ref())
            }
            // hidden: lookup plumbing the boundary tests call
            /// The provider, as a lookup of `key` takes it.
            #[doc(hidden)]
            pub fn lookup<$($params)*>(&self, key: &$key) -> Option<&Arc<$provider>> {
                self.get(key.crossing.as_ref())
            }
        }
    };
}
crossing_of!(
    BlockProviderOf,
    dyn BlockCapabilityProvider<T>,
    [T: ?Sized + 'static],
    BlockCrossing<T>,
    CapabilityKey<T>
);
crossing_of!(
    ItemProviderOf,
    dyn crate::ItemCapabilityProvider<T>,
    [T: ?Sized + 'static],
    ItemCrossing<T>,
    ItemCapabilityKey<T>
);
crossing_of!(
    EntityProviderOf,
    dyn crate::EntityCapabilityProvider<T, C>,
    [T: ?Sized + 'static, C: 'static],
    EntityCrossing<T, C>,
    EntityCapabilityKey<T, C>
);
