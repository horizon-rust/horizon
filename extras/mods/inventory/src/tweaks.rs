//! Mouse Tweaks controls on the typed mod API:
//! - Right-drag holding a stack: place one item into each entered slot immediately.
//! - Left-drag holding a stack (before vanilla's quick-craft drag spreads past 1 slot):
//!   gather matching stacks into the hand (or quick-move them when Shift is held).
//! - Shift + left-drag with an empty hand: quick-move every entered slot.
//! - Scroll wheel over a slot with an empty hand: push one item (scroll down) or pull one
//!   item (scroll up) between the opposite inventory sides, preserving vanilla bundle scroll.

use crate::plan::same_stack_kind;
use mod_api::{
    ClientHost, DragKind, ItemResource, ItemStack, MenuClick, MenuRef, MenuSlotKind, MouseButton,
};

/// Active drag gesture tracked by Mouse Tweaks.
#[derive(Clone, Debug)]
struct Drag {
    right: bool,
    held: Option<ItemStack>,
    active: bool,
    visited: Vec<usize>,
}

/// Per-client Mouse Tweaks state.
#[derive(Default)]
pub struct TweaksState {
    drag: Option<Drag>,
    wheel: f64,
}

impl TweaksState {
    pub fn reset(&mut self) {
        self.drag = None;
        self.wheel = 0.0;
    }

    /// Handle a mouse press in a container menu. Returns `true` when Mouse Tweaks consumes the
    /// press (right-drag place-one).
    pub fn on_press(
        &mut self,
        host: &mut dyn ClientHost,
        menu: MenuRef,
        right: bool,
        shift: bool,
    ) -> bool {
        self.drag = None;
        let Some(slot) = menu.hovered_slot(host) else {
            return false;
        };
        let Some(kinds) = menu.slot_kinds(host) else {
            return false;
        };
        if !tweak_menu_supported(&kinds) {
            return false;
        }
        let held = menu.carried(host).flatten();
        if right {
            if shift || held.is_none() || matches!(kinds.get(slot), Some(MenuSlotKind::Result)) {
                return false;
            }
            let mut drag = Drag {
                right: true,
                held,
                active: true,
                visited: vec![slot],
            };
            place_one(host, menu, &mut drag, slot);
            let _ = menu.cancel_quick_craft(host);
            self.drag = Some(drag);
            return true;
        }
        if held.is_some() || shift {
            self.drag = Some(Drag {
                right: false,
                held,
                active: false,
                visited: vec![slot],
            });
        }
        false
    }

    /// Handle pointer drag movement while a mouse button is held. Returns `true` when Mouse
    /// Tweaks owns the drag (preventing vanilla's quick-craft drag from growing).
    pub fn on_drag(&mut self, host: &mut dyn ClientHost, menu: MenuRef, shift: bool) -> bool {
        let Some(mut drag) = self.drag.take() else {
            return false;
        };
        let was_active = drag.active;
        let entered = menu
            .hovered_slot(host)
            .filter(|s| !drag.visited.contains(s));
        if let Some(slot) = entered {
            drag.visited.push(slot);
            let stack = menu.slot(host, slot).flatten();
            if drag.right {
                place_one(host, menu, &mut drag, slot);
            } else if let Some(held) = drag.held.clone() {
                let spread = menu.quick_craft_slot_count(host).is_some_and(|n| n > 1);
                if let Some(s) = stack.filter(|s| same_stack_kind(s, &held))
                    && (drag.active || !spread)
                {
                    if !drag.active {
                        drag.active = true;
                        let _ = menu.cancel_quick_craft(host);
                    }
                    if shift {
                        let _ = menu.click(host, &[MenuClick::QuickMove { slot }]);
                    } else {
                        let max = max_stack_size(host, &s);
                        if held.count() + s.count() <= max
                            && menu.click(
                                host,
                                &[
                                    MenuClick::Pickup {
                                        slot: Some(slot),
                                        button: MouseButton::Left,
                                    },
                                    MenuClick::Pickup {
                                        slot: Some(slot),
                                        button: MouseButton::Left,
                                    },
                                ],
                            )
                        {
                            let mut next = held;
                            let _ = next.grow(s.count());
                            drag.held = Some(next);
                        }
                    }
                }
            } else if shift && stack.is_some() {
                drag.active = true;
                let _ = menu.click(host, &[MenuClick::QuickMove { slot }]);
            }
        }
        let owned = drag.active || was_active;
        self.drag = Some(drag);
        owned
    }

    /// Handle mouse button release. Returns `true` if the release belongs to a drag taken over
    /// by Mouse Tweaks (so vanilla's release handler should not run).
    pub fn on_release(&mut self) -> bool {
        self.drag.take().is_some_and(|d| d.active)
    }

    /// Handle scroll wheel over a container menu. Returns `true` when Mouse Tweaks consumed it.
    pub fn on_scroll(&mut self, host: &mut dyn ClientHost, menu: MenuRef, delta_y: f64) -> bool {
        if menu.carried(host).flatten().is_some() {
            return false;
        }
        let Some(slot) = menu.hovered_slot(host) else {
            self.wheel = 0.0;
            return false;
        };
        let Some(kinds) = menu.slot_kinds(host) else {
            return false;
        };
        if !tweak_menu_supported(&kinds) {
            return false;
        }
        // Leave vanilla bundle scrolling alone.
        if let Some(stack) = menu.slot(host, slot).flatten()
            && is_bundle(&stack.item().id(host))
        {
            return false;
        }
        self.wheel += delta_y;
        let steps = self.wheel.trunc();
        self.wheel -= steps;
        let count = steps.abs() as u32;
        for _ in 0..count {
            if steps < 0.0 {
                wheel_push(host, menu, &kinds, slot);
            } else {
                wheel_pull(host, menu, &kinds, slot);
            }
        }
        true
    }
}

fn is_bundle(item_id: &str) -> bool {
    item_id == "minecraft:bundle" || item_id.ends_with("_bundle")
}

/// Only run Mouse Tweaks on menus whose slots are standard inventory/storage/crafting/furnace
/// layouts (skipping unclassified workstation menus like anvils, beacons, merchants, enchanting).
fn tweak_menu_supported(kinds: &[MenuSlotKind]) -> bool {
    !kinds.is_empty() && !kinds.iter().all(|k| matches!(k, MenuSlotKind::Other))
}

fn max_stack_size(host: &dyn ClientHost, stack: &ItemStack) -> u32 {
    host.max_stack_size(stack.item()).unwrap_or(64)
}

fn takes_one(host: &dyn ClientHost, menu: MenuRef, slot: usize, stack: &ItemStack) -> bool {
    let Some(cap) = menu.slot_holds(host, slot, stack) else {
        return false;
    };
    if cap == 0 {
        return false;
    }
    match menu.slot(host, slot).flatten() {
        None => true,
        Some(existing) => same_stack_kind(&existing, stack) && existing.count() < cap,
    }
}

fn place_one(host: &mut dyn ClientHost, menu: MenuRef, drag: &mut Drag, slot: usize) {
    let Some(held) = drag.held.clone() else {
        return;
    };
    if takes_one(host, menu, slot, &held)
        && menu.click(
            host,
            &[MenuClick::Drag {
                kind: DragKind::One,
                slots: vec![slot],
            }],
        )
    {
        drag.held = held.shrink(1);
    }
}

/// Push one item from `slot` to the first destination slot accepting it.
fn wheel_push(host: &mut dyn ClientHost, menu: MenuRef, kinds: &[MenuSlotKind], slot: usize) {
    let Some(stack) = menu.slot(host, slot).flatten() else {
        return;
    };
    let targets = find_push_slots(host, menu, kinds, slot, &stack);
    let Some(&target) = targets.iter().find(|&&s| takes_one(host, menu, s, &stack)) else {
        return;
    };
    if matches!(kinds.get(slot), Some(MenuSlotKind::Result)) {
        if menu.click(
            host,
            &[MenuClick::Pickup {
                slot: Some(slot),
                button: MouseButton::Left,
            }],
        ) && menu.carried(host).flatten().is_some()
        {
            let _ = menu.click(
                host,
                &[MenuClick::Drag {
                    kind: DragKind::Split,
                    slots: vec![target],
                }],
            );
        }
        return;
    }
    let mut clicks = vec![
        MenuClick::Pickup {
            slot: Some(slot),
            button: MouseButton::Left,
        },
        MenuClick::Drag {
            kind: DragKind::One,
            slots: vec![target],
        },
    ];
    if stack.count() > 1 {
        clicks.push(MenuClick::Drag {
            kind: DragKind::Split,
            slots: vec![slot],
        });
    }
    let _ = menu.click(host, &clicks);
}

/// Pull one matching item into `slot` from the opposite side of the open menu.
fn wheel_pull(host: &mut dyn ClientHost, menu: MenuRef, kinds: &[MenuSlotKind], slot: usize) {
    let Some(stack) = menu.slot(host, slot).flatten() else {
        return;
    };
    if !takes_one(host, menu, slot, &stack) {
        return;
    }
    let candidates = find_pull_slots(kinds, slot);
    let source = candidates.into_iter().find(|&s| {
        s != slot
            && !matches!(kinds.get(s), Some(MenuSlotKind::Result))
            && menu
                .slot(host, s)
                .flatten()
                .is_some_and(|other| same_stack_kind(&other, &stack))
    });
    let Some(source) = source else {
        return;
    };
    let source_count = menu.slot(host, source).flatten().map_or(1, |s| s.count());
    let mut clicks = vec![
        MenuClick::Pickup {
            slot: Some(source),
            button: MouseButton::Left,
        },
        MenuClick::Drag {
            kind: DragKind::One,
            slots: vec![slot],
        },
    ];
    if source_count > 1 {
        clicks.push(MenuClick::Drag {
            kind: DragKind::Split,
            slots: vec![source],
        });
    }
    let _ = menu.click(host, &clicks);
}

fn is_player_slot(kind: MenuSlotKind) -> bool {
    matches!(kind, MenuSlotKind::Player(_))
}

/// Candidate destination slots for pushing an item out of `slot`, ordered with partial matching
/// stacks first (matching Mouse Tweaks / vanilla `quickMoveStack` priority).
fn find_push_slots(
    host: &dyn ClientHost,
    menu: MenuRef,
    kinds: &[MenuSlotKind],
    slot: usize,
    stack: &ItemStack,
) -> Vec<usize> {
    let has_container = kinds
        .iter()
        .any(|k| matches!(k, MenuSlotKind::Storage | MenuSlotKind::Equipment));
    let raw: Vec<usize> = match kinds.get(slot).copied() {
        Some(MenuSlotKind::Player(p)) if !has_container => {
            // Player inventory: check equippable armor/offhand first, then toggle hotbar <-> main.
            let mut out = Vec::new();
            if let Some(equip) = ItemResource::of(stack).equippable_slot(host) {
                let target_player_idx = match equip.as_str() {
                    "feet" => Some(36),
                    "legs" => Some(37),
                    "chest" => Some(38),
                    "head" => Some(39),
                    "offhand" => Some(40),
                    _ => None,
                };
                if let Some(tp) = target_player_idx
                    && p != tp
                    && let Some(idx) = kinds.iter().position(|k| *k == MenuSlotKind::Player(tp))
                {
                    out.push(idx);
                }
            }
            if p < 9 {
                // Hotbar -> main inventory (9..=35)
                out.extend(
                    kinds
                        .iter()
                        .enumerate()
                        .filter(|(_, k)| matches!(k, MenuSlotKind::Player(9..=35)))
                        .map(|(i, _)| i),
                );
            } else {
                // Main/armor/offhand -> hotbar (0..=8), then main if from armor/offhand
                out.extend(
                    kinds
                        .iter()
                        .enumerate()
                        .filter(|(_, k)| matches!(k, MenuSlotKind::Player(0..=8)))
                        .map(|(i, _)| i),
                );
                if p >= 36 {
                    out.extend(
                        kinds
                            .iter()
                            .enumerate()
                            .filter(|(_, k)| matches!(k, MenuSlotKind::Player(9..=35)))
                            .map(|(i, _)| i),
                    );
                }
            }
            out
        }
        Some(MenuSlotKind::Player(_)) => {
            // Player slot in a container menu -> container storage/equipment slots.
            kinds
                .iter()
                .enumerate()
                .filter(|(_, k)| matches!(k, MenuSlotKind::Storage | MenuSlotKind::Equipment))
                .map(|(i, _)| i)
                .collect()
        }
        _ => {
            // Container / crafting / result slot -> player inventory (main then hotbar, matching vanilla).
            let mut out: Vec<usize> = kinds
                .iter()
                .enumerate()
                .filter(|(_, k)| matches!(k, MenuSlotKind::Player(9..=35)))
                .map(|(i, _)| i)
                .collect();
            out.extend(
                kinds
                    .iter()
                    .enumerate()
                    .filter(|(_, k)| matches!(k, MenuSlotKind::Player(0..=8)))
                    .map(|(i, _)| i),
            );
            out
        }
    };

    // Prefer slots already holding a matching partial stack, then empty slots.
    let mut partial = Vec::new();
    let mut empty = Vec::new();
    for s in raw {
        if s == slot {
            continue;
        }
        match menu.slot(host, s).flatten() {
            Some(existing) if same_stack_kind(&existing, stack) => partial.push(s),
            None => empty.push(s),
            _ => {}
        }
    }
    partial.extend(empty);
    partial
}

/// Candidate source slots for pulling a matching item into `slot`.
fn find_pull_slots(kinds: &[MenuSlotKind], slot: usize) -> Vec<usize> {
    let has_container = kinds
        .iter()
        .any(|k| matches!(k, MenuSlotKind::Storage | MenuSlotKind::Equipment));
    match kinds.get(slot).copied() {
        Some(MenuSlotKind::Player(p)) if !has_container => {
            if p < 9 {
                kinds
                    .iter()
                    .enumerate()
                    .filter(|(_, k)| matches!(k, MenuSlotKind::Player(9..=35)))
                    .map(|(i, _)| i)
                    .collect()
            } else {
                kinds
                    .iter()
                    .enumerate()
                    .filter(|(_, k)| matches!(k, MenuSlotKind::Player(0..=8)))
                    .map(|(i, _)| i)
                    .collect()
            }
        }
        Some(MenuSlotKind::Player(_)) => kinds
            .iter()
            .enumerate()
            .filter(|(_, k)| !is_player_slot(**k) && !matches!(k, MenuSlotKind::Result))
            .map(|(i, _)| i)
            .collect(),
        _ => kinds
            .iter()
            .enumerate()
            .filter(|(_, k)| matches!(k, MenuSlotKind::Player(0..=35)))
            .map(|(i, _)| i)
            .collect(),
    }
}
