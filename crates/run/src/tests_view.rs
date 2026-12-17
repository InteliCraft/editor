//! [`TestResultsView`]: the test tree and status line of a Cargo test run
//! (`SMTestRunnerResultsForm`).

use std::collections::HashSet;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, EventEmitter, IntoElement, Render, SharedString,
    Subscription, Window, div, relative,
};
use ij_assets::{IconKey, icons};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::{ActionButton, LazyTree, TreeDelegate, TreeEvent, TreeNode, TreeState};

use crate::console::strip_ansi;
use crate::libtest::{
    LibtestParser, StatusTone, TestResult, TestRun, TestStatus, format_duration, status_line,
};

/// A node of the test tree: the root, a suite, a module or a test.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TestNodeId(SharedString);

impl TestNodeId {
    /// The root, "Test Results".
    pub fn root() -> Self {
        Self("root".into())
    }

    /// The test called `name` in suite `suite`.
    pub fn test(suite: usize, name: &str) -> Self {
        Self(format!("{suite}/{name}#test").into())
    }

    fn group(suite: usize, prefix: &str) -> Self {
        Self(format!("{suite}/{prefix}").into())
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The suite and the name or module prefix, for every node but the
    /// root.
    fn parts(&self) -> Option<(usize, &str, bool)> {
        let (suite, rest) = self.0.split_once('/')?;
        let suite = suite.parse().ok()?;
        match rest.strip_suffix("#test") {
            Some(name) => Some((suite, name, true)),
            None => Some((suite, rest, false)),
        }
    }
}

impl From<TestNodeId> for ElementId {
    fn from(id: TestNodeId) -> Self {
        ElementId::from(id.0)
    }
}

/// Which statuses the tree shows.
#[derive(Clone, Copy, Debug)]
struct Filter {
    passed: bool,
    ignored: bool,
}

/// The test tree's nodes over a [`TestRun`].
pub struct TestTree {
    run: TestRun,
    finished: bool,
    stopped: bool,
    filter: Filter,
}

impl TestTree {
    fn visible(&self, test: &TestResult) -> bool {
        match test.status() {
            TestStatus::Passed => self.filter.passed,
            TestStatus::Ignored => self.filter.ignored,
            TestStatus::Failed => true,
        }
    }

    /// The tests under `node`.
    fn tests_under<'a>(&'a self, node: &TestNodeId) -> Vec<&'a TestResult> {
        let parts = node.parts();
        self.run
            .tests()
            .iter()
            .filter(|test| match parts {
                None => true,
                Some((suite, name, true)) => test.suite() == suite && test.name() == name,
                Some((suite, prefix, false)) => {
                    test.suite() == suite
                        && (prefix.is_empty() || test.name().starts_with(&format!("{prefix}::")))
                }
            })
            .collect()
    }

    fn icon(&self, node: &TestNodeId) -> IconKey {
        let tests = self.tests_under(node);
        let failed = tests.iter().any(|t| t.status() == TestStatus::Failed);
        let ignored = tests
            .iter()
            .filter(|t| t.status() == TestStatus::Ignored)
            .count();
        if failed {
            icons::run::TEST_FAILED
        } else if !tests.is_empty() && ignored == tests.len() {
            icons::run::TEST_IGNORED
        } else if *node == TestNodeId::root() && self.stopped {
            icons::run::TEST_TERMINATED
        } else if *node == TestNodeId::root() && !self.finished {
            icons::run::TEST_NOT_RUN_YET
        } else if ignored > 0 && node.parts().is_none_or(|(_, _, leaf)| !leaf) {
            icons::run::TEST_PASSED_IGNORED
        } else {
            icons::run::TEST_PASSED
        }
    }

    /// The children of the group `prefix` in `suite`: modules, then tests,
    /// in the order they first finished.
    fn group_children(&self, suite: usize, prefix: &str) -> Vec<TestNodeId> {
        let mut seen = HashSet::new();
        let mut modules = Vec::new();
        let mut leaves = Vec::new();
        for test in self
            .run
            .tests()
            .iter()
            .filter(|t| t.suite() == suite && self.visible(t))
        {
            let rest = if prefix.is_empty() {
                test.name()
            } else {
                match test
                    .name()
                    .strip_prefix(prefix)
                    .and_then(|r| r.strip_prefix("::"))
                {
                    Some(rest) => rest,
                    None => continue,
                }
            };
            match rest.split_once("::") {
                Some((module, _)) => {
                    let path = if prefix.is_empty() {
                        module.to_owned()
                    } else {
                        format!("{prefix}::{module}")
                    };
                    if seen.insert(path.clone()) {
                        modules.push(TestNodeId::group(suite, &path));
                    }
                }
                None => leaves.push(TestNodeId::test(suite, test.name())),
            }
        }
        modules.extend(leaves);
        modules
    }
}

impl TreeDelegate for TestTree {
    type NodeId = TestNodeId;

    fn roots(&self, _: &App) -> Vec<TestNodeId> {
        vec![TestNodeId::root()]
    }

    fn children(&self, node: &TestNodeId, _: &App) -> Vec<TestNodeId> {
        match node.parts() {
            None if self.run.suites().len() > 1 => (0..self.run.suites().len())
                .filter(|suite| self.run.tests().iter().any(|t| t.suite() == *suite))
                .map(|suite| TestNodeId::group(suite, ""))
                .collect(),
            None => self.group_children(0, ""),
            Some((_, _, true)) => Vec::new(),
            Some((suite, prefix, false)) => self.group_children(suite, prefix),
        }
    }

    fn is_expandable(&self, node: &TestNodeId, _: &App) -> bool {
        !node.parts().is_some_and(|(_, _, leaf)| leaf)
    }

    fn node(&self, node: &TestNodeId, _: &App) -> TreeNode {
        let icon = self.icon(node);
        match node.parts() {
            None => {
                let tree = TreeNode::new("Test Results").icon(icon);
                match self.run.duration().filter(|_| self.finished) {
                    Some(duration) => tree.secondary(format_duration(duration)),
                    None => tree,
                }
            }
            Some((suite, "", false)) => {
                let name = self.run.suites().get(suite).map_or("tests", |s| s.name());
                TreeNode::new(name.to_owned()).icon(icon)
            }
            Some((_, path, _)) => {
                let name = path.rsplit("::").next().unwrap_or(path);
                TreeNode::new(name.to_owned()).icon(icon)
            }
        }
    }
}

/// What the tree's selection asks the console to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestSelection {
    /// The root or a group: the whole output.
    All,
    /// One test: what it printed.
    Test { name: String, output: String },
}

/// What a [`TestResultsView`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestResultsEvent {
    /// The selection changed: the console should show this.
    Selected(TestSelection),
}

/// The test results of a Cargo test run: the tree with its toolbar, and
/// the status line with the colored progress bar. The Run tool window lays
/// them out around the console ([`Self::render_status_line`]).
///
/// Output lines are fed with [`Self::feed_line`]; escape sequences are
/// stripped first.
pub struct TestResultsView {
    parser: LibtestParser,
    tree: Entity<TreeState<TestTree>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TestResultsEvent> for TestResultsView {}

impl TestResultsView {
    /// An empty view.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| {
            TreeState::new(
                TestTree {
                    run: TestRun::default(),
                    finished: false,
                    stopped: false,
                    filter: Filter {
                        passed: true,
                        ignored: true,
                    },
                },
                cx,
            )
        });
        let subscriptions = vec![cx.subscribe_in(&tree, window, Self::on_tree_event)];
        let mut this = Self {
            parser: LibtestParser::new(),
            tree,
            _subscriptions: subscriptions,
        };
        this.refresh(cx);
        this
    }

    /// The tree state.
    pub fn tree(&self) -> &Entity<TreeState<TestTree>> {
        &self.tree
    }

    /// The parsed results.
    pub fn run(&self) -> &TestRun {
        self.parser.run()
    }

    /// The status line's text, without colors.
    pub fn status_text(&self, cx: &App) -> String {
        let finished = self.tree.read(cx).delegate().finished;
        status_line(self.parser.run(), finished)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    /// Reads one line of output.
    pub fn feed_line(&mut self, line: &str, cx: &mut Context<Self>) {
        if self.parser.line(&strip_ansi(line)) {
            self.refresh(cx);
        }
    }

    /// Marks the run ended; `stopped` when it was killed.
    pub fn finish(&mut self, stopped: bool, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, _| {
            let delegate = tree.delegate_mut();
            delegate.finished = true;
            delegate.stopped = stopped && delegate.run.tests().len() < delegate.run.total();
        });
        self.refresh(cx);
    }

    /// Forgets everything, for a rerun.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.parser = LibtestParser::new();
        self.tree.update(cx, |tree, _| {
            let delegate = tree.delegate_mut();
            delegate.finished = false;
            delegate.stopped = false;
        });
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let run = self.parser.run().clone();
        self.tree.update(cx, |tree, cx| {
            tree.delegate_mut().run = run;
            tree.refresh(cx);
            // Every group stays expanded, as IntelliJ expands the tree
            // while tests run.
            let mut pending = vec![TestNodeId::root()];
            while let Some(node) = pending.pop() {
                if tree.delegate().is_expandable(&node, cx) {
                    pending.extend(tree.delegate().children(&node, cx));
                    if !tree.is_expanded(&node) {
                        tree.expand(&node, cx);
                    }
                }
            }
        });
        cx.notify();
    }

    fn set_filter(&mut self, change: impl FnOnce(&mut Filter), cx: &mut Context<Self>) {
        self.tree
            .update(cx, |tree, _| change(&mut tree.delegate_mut().filter));
        self.refresh(cx);
    }

    fn on_tree_event(
        &mut self,
        tree: &Entity<TreeState<TestTree>>,
        event: &TreeEvent<TestNodeId>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event, TreeEvent::SelectionChanged) {
            return;
        }
        let tree = tree.read(cx);
        let selection = match tree.selection() {
            [node] => match node.parts() {
                Some((suite, name, true)) => {
                    self.parser
                        .run()
                        .test(suite, name)
                        .map(|test| TestSelection::Test {
                            name: test.name().to_owned(),
                            output: test.output().to_owned(),
                        })
                }
                _ => Some(TestSelection::All),
            },
            _ => Some(TestSelection::All),
        };
        if let Some(selection) = selection {
            cx.emit(TestResultsEvent::Selected(selection));
        }
    }

    /// The status line (`TestStatusLine`): the colored counts, the grayed
    /// totals, and the progress bar along its bottom.
    pub fn render_status_line(&self, cx: &App) -> AnyElement {
        let tokens = *cx.ij_tokens().run();
        let delegate = self.tree.read(cx).delegate();
        let run = self.parser.run();
        let total = run.total().max(run.tests().len());
        let fraction = if delegate.finished && !delegate.stopped {
            1.
        } else if total == 0 {
            0.
        } else {
            run.tests().len() as f32 / total as f32
        };
        let failed = run.count(TestStatus::Failed) > 0;
        let parts = status_line(run, delegate.finished);
        let text = if parts.is_empty() && !delegate.finished {
            vec![("Starting…".to_owned(), StatusTone::Normal)]
        } else {
            parts
        };
        let color = |tone: StatusTone| match tone {
            StatusTone::Normal => cx.ij_tokens().text().foreground(),
            StatusTone::Failed => tokens.status_failed(),
            StatusTone::Ignored => tokens.status_ignored(),
            StatusTone::Gray => cx.ij_tokens().text().info_foreground(),
        };
        div()
            .id("test-status-line")
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .h(ij_px(tokens.status_line_height(), cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_1()
                    .pl(ij_px(tokens.status_line_inset(), cx))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .children(text.into_iter().map(|(text, tone)| {
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_color(color(tone))
                            .child(text)
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .h(ij_px(tokens.progress_height(), cx))
                    .bg(tokens.progress_track())
                    .child(div().h_full().w(relative(fraction)).bg(if failed {
                        tokens.progress_failed()
                    } else {
                        tokens.progress_passed()
                    })),
            )
            .into_any_element()
    }

    /// The tree's toolbar: Show Passed, Show Ignored, Expand All and
    /// Collapse All (`ToolbarPanel`).
    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().run();
        let filter = self.tree.read(cx).delegate().filter;
        let toggle = |id: &'static str, icon, tooltip: &'static str, on: bool| {
            ActionButton::new(id, icon).tooltip(tooltip).selected(on)
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .h(ij_px(tokens.status_line_height(), cx))
            .pl(ij_px(tokens.status_line_inset() / 2, cx))
            .child(
                toggle(
                    "tests-show-passed",
                    icons::run::SHOW_PASSED,
                    "Show Passed",
                    filter.passed,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_filter(|filter| filter.passed = !filter.passed, cx)
                })),
            )
            .child(
                toggle(
                    "tests-show-ignored",
                    icons::run::SHOW_IGNORED,
                    "Show Ignored",
                    filter.ignored,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_filter(|filter| filter.ignored = !filter.ignored, cx)
                })),
            )
            .child(
                ActionButton::new("tests-expand-all", icons::general::EXPAND_ALL)
                    .tooltip("Expand All")
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(
                ActionButton::new("tests-collapse-all", icons::general::COLLAPSE_ALL)
                    .tooltip("Collapse All")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tree.update(cx, |tree, cx| {
                            let root = TestNodeId::root();
                            for node in tree.delegate().children(&root, cx) {
                                tree.collapse(&node, cx);
                            }
                        });
                    })),
            )
            .into_any_element()
    }
}

impl Render for TestResultsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("test-results-tree")
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(LazyTree::new(&self.tree)),
            )
    }
}
