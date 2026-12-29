use egui::accesskit::{Action, ActionData, ActionRequest, Node, NodeId, Role, TreeUpdate};
use egui::{Context, Event, OutputCommand, RawInput};

pub(crate) struct TestUi {
    ctx: Context,
    tree: Option<TreeUpdate>,
    size: egui::Vec2,
}

impl TestUi {
    pub(crate) fn new() -> Self {
        let ctx = Context::default();
        ctx.enable_accesskit();
        Self {
            ctx,
            tree: None,
            size: egui::vec2(1024., 800.),
        }
    }

    pub(crate) fn resize(&mut self, size: egui::Vec2) {
        self.size = size;
    }

    pub(crate) fn use_app_font(&self) {
        xilink_ui::Window::setup(
            &eframe::CreationContext::_new_kittest(self.ctx.clone()),
            Some(include_bytes!("../static/HarmonyOS.ttf")),
        );
    }

    pub(crate) fn click(&self, name: &str) -> Event {
        self.click_nth(name, 0)
    }

    pub(crate) fn click_nth(&self, name: &str, index: usize) -> Event {
        self.request(Action::Click, name, index, None)
    }

    pub(crate) fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.tree
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .map(|(_, node)| node)
    }

    pub(crate) fn focused(&self) -> Option<&Node> {
        let tree = self.tree.as_ref()?;
        tree.nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .map(|(_, node)| node)
    }

    pub(crate) fn node(&self, name: &str) -> Option<&Node> {
        self.nodes()
            .find(|node| node.label() == Some(name) || node.value() == Some(name))
    }

    pub(crate) fn bounds(&self, name: &str) -> egui::accesskit::Rect {
        self.node(name)
            .and_then(Node::bounds)
            .unwrap_or_else(|| panic!("missing bounds for {name:?}"))
    }

    pub(crate) fn replace(&self, current: &str, value: &str) -> Event {
        self.request(
            Action::SetValue,
            current,
            0,
            Some(ActionData::Value(value.into())),
        )
    }

    pub(crate) fn control(&self, name: &str, index: usize) -> &Node {
        &self.target(Action::Click, name, index).1
    }

    fn target(&self, action: Action, name: &str, index: usize) -> &(NodeId, Node) {
        let tree = self.tree.as_ref().unwrap();
        // Form labels can also advertise Click. The modal leaves disabled
        // controls underneath, and AccessKit updates are not in visual order.
        let mut matches: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, node)| {
                !node.is_disabled()
                    && node.role() != Role::Label
                    && node.supports_action(action)
                    && (node.label() == Some(name) || node.value() == Some(name))
            })
            .collect();
        let top = |n: &Node| n.bounds().map_or(0., |r| r.y0);
        matches.sort_by(|a, b| top(&a.1).total_cmp(&top(&b.1)));
        matches.get(index).copied().unwrap_or_else(|| {
            panic!(
                "missing {name:?} #{index}, available: {:?}",
                tree.nodes
                    .iter()
                    .filter(|(_, n)| n.supports_action(action))
                    .map(|(_, n)| (n.role(), n.label(), n.is_disabled()))
                    .collect::<Vec<_>>()
            )
        })
    }

    fn request(&self, action: Action, name: &str, index: usize, data: Option<ActionData>) -> Event {
        let (id, _) = self.target(action, name, index);
        Event::AccessKitActionRequest(ActionRequest {
            action,
            target_tree: self.tree.as_ref().unwrap().tree_id,
            target_node: *id,
            data,
        })
    }

    pub(crate) fn frame(
        &mut self,
        events: Vec<Event>,
        show: impl FnMut(&mut egui::Ui),
    ) -> Vec<OutputCommand> {
        xilink_ui::controls::prepare_input(&self.ctx, &events);
        let mut output = self.ctx.run_ui(
            RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                events,
                ..Default::default()
            },
            show,
        );
        output.textures_delta.clear();
        self.tree = output.platform_output.accesskit_update;
        output.platform_output.commands
    }
}
