use super::*;
use crate::ui::Form;
use std::time::{SystemTime, UNIX_EPOCH};

type Click = Arc<dyn Fn(&mut Player, &mut Level, usize) -> Result<()> + Send + Sync>;
type Changed = Arc<dyn Fn(&mut Player, &mut Level, &[usize]) -> Result<()> + Send + Sync>;
type Close = Box<dyn FnOnce(&mut Player, Inventory, bool) -> Result<()> + Send + Sync>;

pub struct VirtualWindow {
    title: String,
    inventory: Inventory,
    click: Option<Click>,
    changed: Option<Changed>,
    close: Option<Close>,
}

impl VirtualWindow {
    pub fn new(title: impl Into<String>, mut inventory: Inventory) -> Result<Self> {
        ensure!(
            (1..=54).contains(&inventory.size()),
            "expected 1 to 54 slots"
        );
        inventory.window_aliases = &[CONTAINER_VIRTUAL_CONTAINER];
        let mut title = title.into();
        title.truncate(title.floor_char_boundary(256));
        Ok(Self {
            title,
            inventory,
            click: None,
            changed: None,
            close: None,
        })
    }

    pub fn inventory(&self) -> &Inventory {
        &self.inventory
    }

    pub fn on_click(
        mut self,
        f: impl Fn(&mut Player, &mut Level, usize) -> Result<()> + Send + Sync + 'static,
    ) -> Self {
        self.click = Some(Arc::new(f));
        self
    }

    pub fn on_changed(
        mut self,
        f: impl Fn(&mut Player, &mut Level, &[usize]) -> Result<()> + Send + Sync + 'static,
    ) -> Self {
        self.changed = Some(Arc::new(f));
        self
    }

    pub fn on_close(
        mut self,
        f: impl FnOnce(&mut Player, Inventory, bool) -> Result<()> + Send + Sync + 'static,
    ) -> Self {
        self.close = Some(Box::new(f));
        self
    }
}

pub(super) enum Screen {
    Form(u32, Form),
    Block(i32, BlockPos),
    Inventory,
}

impl Player {
    pub fn virtual_window(&self) -> Option<&VirtualWindow> {
        self.windows.virtual_window.as_ref()
    }

    pub fn open_virtual_window(&mut self, window: VirtualWindow) -> Result<()> {
        let replace = self
            .virtual_window()
            .is_some_and(|old| old.inventory.size() == window.inventory.size());
        if !replace {
            if let Some(block) = &self.windows.block {
                self.finish_window(block.id, true)?;
            } else if self.windows.personal {
                self.finish_window(0, true)?;
            } else {
                self.return_cursor()?;
            }
            self.close_virtual_window()?;
        }
        self.windows.waiting = None;
        self.windows.revision = self.windows.revision.wrapping_add(1);
        self.windows.virtual_window = Some(window);
        if !self.windows.closing {
            self.show_virtual_window(replace)?;
        }
        Ok(())
    }

    fn show_virtual_window(&mut self, replace: bool) -> Result<()> {
        let Some(window) = &self.windows.virtual_window else {
            return Ok(());
        };
        if !replace {
            let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
            self.windows.session = self.windows.session.max(now) + 1;
            self.windows.counter = self.windows.counter % 99 + 1;
            self.send(&VirtualContainerOpen {
                window_id: self.windows.counter,
                session_id: self.windows.session,
                title: window.title.clone(),
                content: vec![ItemInstance::default(); window.inventory.size()],
            })?;
        }
        self.send(&window.inventory.content(self.windows.counter.into()))
    }

    pub fn set_virtual_item(&mut self, slot: usize, stack: Stack) -> Result<()> {
        let window = self
            .windows
            .virtual_window
            .as_mut()
            .context("no virtual window")?;
        window.inventory.set_item(slot, stack)?;
        if !self.windows.closing {
            let new_item = window.inventory.item(slot)?.instance();
            self.send(&InventorySlot {
                window_id: self.windows.counter.into(),
                slot: slot as u32,
                new_item,
                ..Default::default()
            })?;
        }
        Ok(())
    }

    fn return_cursor(&mut self) -> Result<()> {
        if !self.data.inventory.ui().is_empty() {
            self.data.inventory.close_crafting();
            self.sync_inventory()?;
            self.send(&self.data.inventory.ui().content(WINDOW_IDUI as u32))?;
        }
        Ok(())
    }

    pub fn close_virtual_window(&mut self) -> Result<()> {
        self.finish_virtual(false)
    }

    fn finish_virtual(&mut self, by_client: bool) -> Result<()> {
        let Some(window) = self.windows.virtual_window.take() else {
            return Ok(());
        };
        self.windows.revision = self.windows.revision.wrapping_add(1);
        let sent = if !by_client && !self.windows.closing {
            self.windows.closing = true;
            self.send(&VirtualContainerClose {
                session_id: self.windows.session,
                kind: VIRTUAL_CONTAINER_CLOSE_KIND_REQUEST as u8,
                cause: VIRTUAL_CONTAINER_CLOSE_CAUSE_SERVER_REQUESTED as u8,
            })
        } else {
            Ok(())
        };
        if let Some(close) = window.close {
            close(self, window.inventory, by_client)?;
        }
        sent
    }

    pub(in crate::server) fn virtual_closed(
        &mut self,
        packet: &VirtualContainerClose,
        level: &mut Level,
    ) -> Result<()> {
        if packet.kind != VIRTUAL_CONTAINER_CLOSE_KIND_CLOSED as u8 {
            return Ok(());
        }
        self.send(&VirtualContainerClose {
            session_id: packet.session_id,
            kind: VIRTUAL_CONTAINER_CLOSE_KIND_CONFIRMED as u8,
            ..Default::default()
        })?;
        if packet.session_id != self.windows.session {
            return Ok(());
        }
        if self.windows.closing {
            self.return_cursor()?;
            self.windows.closing = false;
            match self.windows.waiting.take() {
                Some(Screen::Form(id, form)) => self.send_form(id, form)?,
                Some(Screen::Block(dim, pos))
                    if dim == level.dimension.id() && self.data.game_mode != 3 =>
                {
                    self.open_block_window(level, pos)?;
                }
                Some(Screen::Inventory) => self.open_inventory()?,
                Some(Screen::Block(..)) => {}
                None => self.show_virtual_window(false)?,
            }
        } else if self.virtual_window().is_some() {
            self.return_cursor()?;
            self.finish_virtual(true)?;
        }
        Ok(())
    }

    pub(super) fn defer_screen(&mut self, screen: Screen) -> Result<bool> {
        self.close_virtual_window()?;
        if self.windows.closing {
            self.windows.virtual_window = None;
            self.windows.waiting = Some(screen);
        }
        Ok(self.windows.closing)
    }

    pub(in crate::server) fn reset_screens(&mut self) -> Result<()> {
        self.close_virtual_window()?;
        self.windows.waiting = None;
        self.windows.virtual_window = None;
        Ok(())
    }

    pub fn show_form(&mut self, form: Form) -> Result<u32> {
        ensure!(self.forms.len() < 64, "too many pending forms");
        self.close_virtual_window()?;
        self.next_form = self.next_form.wrapping_add(1);
        let id = self.next_form;
        if self.windows.closing {
            self.windows.virtual_window = None;
            self.windows.waiting = Some(Screen::Form(id, form));
        } else {
            self.send_form(id, form)?;
        }
        Ok(id)
    }

    fn send_form(&mut self, id: u32, form: Form) -> Result<()> {
        self.send(&form.request(id)?)?;
        self.forms.insert(id, form);
        Ok(())
    }

    pub fn close_form(&mut self) -> Result<()> {
        if matches!(self.windows.waiting, Some(Screen::Form(..))) {
            self.windows.waiting = None;
        }
        self.forms.clear();
        self.send(&ClientBoundCloseForm::default())
    }
}

enum Decision {
    Apply,
    Reject,
    Click(usize),
}

fn virtual_slot(slot: &StackRequestSlotInfo) -> bool {
    i32::from(slot.container.container_id) == CONTAINER_VIRTUAL_CONTAINER
}

impl VirtualWindow {
    fn check(&self, req: &ItemStackRequestData) -> Decision {
        use StackRequestAction::*;
        let mut decision = Decision::Apply;
        for (i, action) in req.actions.iter().enumerate() {
            let (source, destination) = match action {
                TakeStackRequestAction(a) => {
                    let t = &a.transfer_stack_request_action;
                    (&t.source, Some(&t.destination))
                }
                PlaceStackRequestAction(a) => {
                    let t = &a.transfer_stack_request_action;
                    (&t.source, Some(&t.destination))
                }
                SwapStackRequestAction(a) => (&a.source, Some(&a.destination)),
                DropStackRequestAction(a) => {
                    if i + 1 != req.actions.len() {
                        return Decision::Reject;
                    }
                    (&a.source, None)
                }
                DestroyStackRequestAction(a) if virtual_slot(&a.source) => return Decision::Reject,
                ConsumeStackRequestAction(a)
                    if virtual_slot(&a.destroy_stack_request_action.source) =>
                {
                    return Decision::Reject;
                }
                _ => continue,
            };
            if self.click.is_none() {
                continue;
            }
            for slot in [Some(source), destination]
                .into_iter()
                .flatten()
                .filter(|s| virtual_slot(s))
            {
                if matches!(decision, Decision::Click(_)) {
                    continue;
                }
                decision = Decision::Reject;
                let index = usize::from(slot.slot);
                if destination.is_some()
                    && slot.container.dynamic_container_id.is_none()
                    && let Ok(stack) = self.inventory.item(index)
                    && !stack.is_empty()
                    && stack.id() == slot.stack_network_id
                {
                    decision = Decision::Click(index);
                }
            }
        }
        decision
    }
}

impl Player {
    pub(super) fn virtual_request(
        &mut self,
        packet: &ItemStackRequest,
        catalog: &Catalog,
        level: &mut Level,
    ) -> Result<()> {
        let revision = self.windows.revision;
        let old = self.data.living.experience;
        for req in &packet.requests {
            let window = self
                .windows
                .virtual_window
                .as_mut()
                .filter(|_| self.windows.revision == revision);
            let decision = window.as_deref().map_or(Decision::Reject, |w| w.check(req));
            let response = match (window, &decision) {
                (Some(w), Decision::Apply) => self.data.inventory.request_one(
                    req,
                    catalog,
                    self.data.game_mode == 1,
                    Some(&mut w.inventory),
                    &mut self.data.living.experience,
                ),
                _ => ItemStackResponseData {
                    request_id: req.request_id,
                    status: ITEM_STACK_RESPONSE_STATUS_ERROR as u8,
                    ..Default::default()
                },
            };
            let changed = response
                .container_info
                .iter()
                .find(|info| i32::from(info.container.container_id) == CONTAINER_VIRTUAL_CONTAINER)
                .map(|info| {
                    info.slot_info
                        .iter()
                        .map(|s| usize::from(s.slot))
                        .collect::<Vec<_>>()
                });
            self.send(&ItemStackResponse {
                responses: vec![response],
            })?;
            if let Decision::Click(slot) = decision
                && let Some(click) = self.virtual_window().and_then(|w| w.click.clone())
            {
                click(self, level, slot)?;
            } else if let Some(slots) = changed
                && let Some(callback) = self.virtual_window().and_then(|w| w.changed.clone())
            {
                callback(self, level, &slots)?;
            }
        }
        if old != self.data.living.experience {
            self.send(&self.attributes())?;
        }
        Ok(())
    }
}
