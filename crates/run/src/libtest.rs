//! Test results from libtest's plain output, as `cargo test` prints it on
//! stable Rust: `test name ... ok`, the failures section and the
//! `test result:` summary of each test binary.

use std::time::Duration;

/// How a test ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TestStatus {
    Passed,
    Failed,
    Ignored,
}

/// One finished test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestResult {
    suite: usize,
    name: String,
    status: TestStatus,
    output: String,
}

impl TestResult {
    /// The index of its suite in [`TestRun::suites`].
    pub fn suite(&self) -> usize {
        self.suite
    }

    /// The full test name, `tests::adds`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How it ended.
    pub fn status(&self) -> TestStatus {
        self.status
    }

    /// What it printed, from the failures section.
    pub fn output(&self) -> &str {
        &self.output
    }
}

/// The `test result:` line of a suite.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SuiteSummary {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    pub measured: usize,
    pub filtered_out: usize,
    pub duration: Option<Duration>,
}

/// The tests of one test binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suite {
    name: String,
    total: usize,
    summary: Option<SuiteSummary>,
}

impl Suite {
    /// The binary's name (`inventory`), or `"tests"` when cargo did not say.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How many tests libtest announced.
    pub fn total(&self) -> usize {
        self.total
    }

    /// The summary, once the suite ended.
    pub fn summary(&self) -> Option<&SuiteSummary> {
        self.summary.as_ref()
    }
}

/// Everything parsed so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestRun {
    suites: Vec<Suite>,
    tests: Vec<TestResult>,
}

impl TestRun {
    /// The test binaries, in run order.
    pub fn suites(&self) -> &[Suite] {
        &self.suites
    }

    /// The finished tests, in the order they finished.
    pub fn tests(&self) -> &[TestResult] {
        &self.tests
    }

    /// The test called `name` in `suite`.
    pub fn test(&self, suite: usize, name: &str) -> Option<&TestResult> {
        self.tests
            .iter()
            .find(|test| test.suite == suite && test.name == name)
    }

    /// How many tests libtest announced in all suites.
    pub fn total(&self) -> usize {
        self.suites.iter().map(|suite| suite.total).sum()
    }

    /// How many tests ended with `status`.
    pub fn count(&self, status: TestStatus) -> usize {
        self.tests
            .iter()
            .filter(|test| test.status == status)
            .count()
    }

    /// The summed suite durations.
    pub fn duration(&self) -> Option<Duration> {
        self.suites
            .iter()
            .filter_map(|suite| suite.summary.and_then(|summary| summary.duration))
            .reduce(|a, b| a + b)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Section {
    /// Test lines.
    #[default]
    Tests,
    /// After the first `failures:`: `---- name stdout ----` blocks.
    FailureOutput,
    /// After the second `failures:`: the list of failed names.
    FailureList,
}

/// Feeds libtest output, line by line, into a [`TestRun`].
///
/// Lines are expected without escape sequences; stdout and stderr may both
/// be fed (cargo announces each test binary on stderr).
#[derive(Clone, Debug, Default)]
pub struct LibtestParser {
    run: TestRun,
    section: Section,
    /// The suite name cargo announced for the next `running N tests`.
    pending_name: Option<String>,
    /// The test whose failure output is being read.
    capturing: Option<usize>,
}

impl LibtestParser {
    /// A parser that has seen nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// What has been parsed.
    pub fn run(&self) -> &TestRun {
        &self.run
    }

    /// Reads one line (without its newline). Returns whether the results
    /// changed.
    pub fn line(&mut self, line: &str) -> bool {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Running ") {
            self.pending_name = Some(suite_name(rest));
            return false;
        }
        if let Some(rest) = trimmed.strip_prefix("Doc-tests ") {
            self.pending_name = Some(format!("{} (doc-tests)", rest.trim()));
            return false;
        }
        if let Some(count) = trimmed
            .strip_prefix("running ")
            .and_then(|rest| rest.strip_suffix(" tests").or(rest.strip_suffix(" test")))
            .and_then(|count| count.parse::<usize>().ok())
        {
            let name = self.pending_name.take().unwrap_or_else(|| "tests".into());
            self.run.suites.push(Suite {
                name,
                total: count,
                summary: None,
            });
            self.finish_capture();
            self.section = Section::Tests;
            return true;
        }
        if let Some(rest) = trimmed.strip_prefix("test result: ") {
            self.finish_capture();
            self.section = Section::Tests;
            let summary = parse_summary(rest);
            if let Some(suite) = self.run.suites.last_mut() {
                suite.summary = Some(summary);
            }
            return true;
        }
        if trimmed == "failures:" {
            self.finish_capture();
            self.section = match self.section {
                Section::Tests => Section::FailureOutput,
                _ => Section::FailureList,
            };
            return false;
        }
        match self.section {
            Section::Tests => self.test_line(trimmed),
            Section::FailureOutput => self.failure_line(line),
            Section::FailureList => false,
        }
    }

    fn current_suite(&mut self) -> usize {
        if self.run.suites.is_empty() {
            self.run.suites.push(Suite {
                name: self.pending_name.take().unwrap_or_else(|| "tests".into()),
                total: 0,
                summary: None,
            });
        }
        self.run.suites.len() - 1
    }

    fn test_line(&mut self, line: &str) -> bool {
        let Some(rest) = line.strip_prefix("test ") else {
            return false;
        };
        let Some((name, outcome)) = rest.split_once(" ... ") else {
            return false;
        };
        let status = match outcome.trim() {
            "ok" => TestStatus::Passed,
            "FAILED" => TestStatus::Failed,
            other if other.starts_with("ignored") => TestStatus::Ignored,
            other if other.starts_with("bench:") => TestStatus::Passed,
            _ => return false,
        };
        let suite = self.current_suite();
        let name = name.trim().to_owned();
        match self
            .run
            .tests
            .iter_mut()
            .find(|test| test.suite == suite && test.name == name)
        {
            Some(test) => test.status = status,
            None => self.run.tests.push(TestResult {
                suite,
                name,
                status,
                output: String::new(),
            }),
        }
        true
    }

    fn failure_line(&mut self, line: &str) -> bool {
        let trimmed = line.trim();
        if let Some(header) = trimmed
            .strip_prefix("---- ")
            .and_then(|rest| rest.strip_suffix(" ----"))
        {
            let name = header
                .strip_suffix(" stdout")
                .or(header.strip_suffix(" stderr"))
                .unwrap_or(header);
            self.finish_capture();
            let suite = self.current_suite();
            self.capturing = self
                .run
                .tests
                .iter()
                .position(|test| test.suite == suite && test.name == name);
            return false;
        }
        let Some(ix) = self.capturing else {
            return false;
        };
        let output = &mut self.run.tests[ix].output;
        // The block starts and ends with blank lines; keep the inner ones.
        if output.is_empty() && trimmed.is_empty() {
            return false;
        }
        output.push_str(line);
        output.push('\n');
        !trimmed.is_empty()
    }

    /// Ends the failure block being read: its trailing blank lines go.
    fn finish_capture(&mut self) {
        if let Some(ix) = self.capturing.take() {
            let output = &mut self.run.tests[ix].output;
            while output.ends_with("\n\n") {
                output.pop();
            }
        }
    }
}

/// `unittests src/main.rs (target/debug/deps/inventory-3f2a)` →
/// `inventory`; `tests/smoke.rs (target/debug/deps/smoke-91c0)` → `smoke`.
fn suite_name(running: &str) -> String {
    let binary = running
        .rsplit_once('(')
        .and_then(|(_, path)| path.strip_suffix(')'))
        .unwrap_or(running);
    let stem = std::path::Path::new(binary.trim())
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| binary.to_owned());
    match stem.rsplit_once('-') {
        Some((name, hash)) if hash.chars().all(|c| c.is_ascii_hexdigit()) && !name.is_empty() => {
            name.to_owned()
        }
        _ => stem,
    }
}

/// `ok. 2 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s`.
fn parse_summary(text: &str) -> SuiteSummary {
    let mut summary = SuiteSummary::default();
    let body = text.split_once(". ").map_or(text, |(_, body)| body);
    for part in body.split(';') {
        let part = part.trim();
        if let Some(seconds) = part
            .strip_prefix("finished in ")
            .and_then(|rest| rest.strip_suffix('s'))
            .and_then(|seconds| seconds.parse::<f64>().ok())
        {
            summary.duration = Some(Duration::from_secs_f64(seconds));
            continue;
        }
        let Some((count, what)) = part.split_once(' ') else {
            continue;
        };
        let Ok(count) = count.parse::<usize>() else {
            continue;
        };
        match what {
            "passed" => summary.passed = count,
            "failed" => summary.failed = count,
            "ignored" => summary.ignored = count,
            "measured" => summary.measured = count,
            "filtered out" => summary.filtered_out = count,
            _ => {}
        }
    }
    summary
}

/// How a part of the status line is colored (`TestStatusLine`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusTone {
    Normal,
    Failed,
    Ignored,
    /// The grayed description.
    Gray,
}

fn tests_word(count: usize) -> &'static str {
    if count == 1 { "test" } else { "tests" }
}

/// `NlsMessages.formatDurationApproximateNarrow`: `15 ms`, `1 sec 200 ms`,
/// `2 min 3 sec`.
pub fn format_duration(duration: Duration) -> String {
    let ms = duration.as_millis();
    if ms < 1000 {
        return format!("{ms} ms");
    }
    let seconds = ms / 1000;
    if seconds < 60 {
        return match ms % 1000 {
            0 => format!("{seconds} sec"),
            rest => format!("{seconds} sec {rest} ms"),
        };
    }
    match seconds % 60 {
        0 => format!("{} min", seconds / 60),
        rest => format!("{} min {rest} sec", seconds / 60),
    }
}

/// The test status line's text (`TestStatusLine.doFormatTestMessage`): the
/// state, colored by part, then the grayed description. Empty before any
/// test finished.
pub fn status_line(run: &TestRun, finished: bool) -> Vec<(String, StatusTone)> {
    let failed = run.count(TestStatus::Failed);
    let ignored = run.count(TestStatus::Ignored);
    let done = run.tests().len();
    let mut total = run.total();
    if total == 0 {
        total = done;
        if total == 0 {
            return Vec::new();
        }
    }
    let passed = done.saturating_sub(failed + ignored);
    let ongoing = done != total;
    let mut parts = Vec::new();
    if ongoing && finished {
        parts.push(("Stopped. ".to_owned(), StatusTone::Normal));
    }
    let failed_part = |count: usize, comma: bool| {
        (
            format!(
                "{count} {} failed{}",
                tests_word(count),
                if comma { "," } else { "" }
            ),
            StatusTone::Failed,
        )
    };
    if failed == 0 && ignored == 0 {
        parts.push((
            format!("{done} {} passed", tests_word(done)),
            StatusTone::Normal,
        ));
    } else if passed == 0 && ignored == 0 {
        parts.push(failed_part(failed, false));
    } else if failed == 0 && passed == 0 {
        parts.push((
            format!("{ignored} {} ignored", tests_word(ignored)),
            StatusTone::Ignored,
        ));
    } else if ignored == 0 {
        parts.push(failed_part(failed, true));
        parts.push((format!(" {passed} passed"), StatusTone::Normal));
    } else if passed == 0 {
        parts.push(failed_part(failed, true));
        parts.push((" ".into(), StatusTone::Normal));
        parts.push((format!("{ignored} ignored"), StatusTone::Ignored));
    } else if failed == 0 {
        parts.push((
            format!("{passed} {} passed, ", tests_word(passed)),
            StatusTone::Normal,
        ));
        parts.push((format!("{ignored} ignored"), StatusTone::Ignored));
    } else {
        parts.push(failed_part(failed, true));
        parts.push((format!(" {passed} passed, "), StatusTone::Normal));
        parts.push((format!("{ignored} ignored"), StatusTone::Ignored));
    }
    let count = failed + passed + ignored;
    let duration = run.duration().filter(|_| finished).map(format_duration);
    let description = match (ongoing, duration) {
        (true, Some(duration)) => Some(format!("{count} / {total} tests, {duration}")),
        (true, None) => Some(format!("{count} / {total} tests")),
        (false, Some(duration)) => Some(format!("{total} {} total, {duration}", tests_word(total))),
        (false, None) => None,
    };
    if let Some(description) = description {
        parts.push((format!("  {description}"), StatusTone::Gray));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: &str = "   Compiling inventory v0.1.0 (/w)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.41s
     Running unittests src/main.rs (target/debug/deps/inventory-0f3a9c1d2b4e5f60)

running 4 tests
test tests::adds ... ok
test tests::slow ... ignored
test tests::parses ... ignored, needs a network
test tests::subtracts ... FAILED

failures:

---- tests::subtracts stdout ----
computing 2 - 1

thread 'tests::subtracts' panicked at src/main.rs:20:9:
assertion `left == right` failed
  left: 1
 right: 2
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    tests::subtracts

test result: FAILED. 1 passed; 1 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.02s

error: test failed, to rerun pass `--bin inventory`
";

    fn parse(text: &str) -> TestRun {
        let mut parser = LibtestParser::new();
        for line in text.lines() {
            parser.line(line);
        }
        parser.run().clone()
    }

    #[test]
    fn statuses_failures_and_summary() {
        let run = parse(OUTPUT);
        assert_eq!(run.suites().len(), 1);
        assert_eq!(run.suites()[0].name(), "inventory");
        assert_eq!(run.total(), 4);
        let statuses: Vec<_> = run.tests().iter().map(|t| (t.name(), t.status())).collect();
        assert_eq!(
            statuses,
            [
                ("tests::adds", TestStatus::Passed),
                ("tests::slow", TestStatus::Ignored),
                ("tests::parses", TestStatus::Ignored),
                ("tests::subtracts", TestStatus::Failed),
            ]
        );
        let failed = run.test(0, "tests::subtracts").unwrap();
        assert_eq!(
            failed.output(),
            "computing 2 - 1\n\nthread 'tests::subtracts' panicked at src/main.rs:20:9:\n\
             assertion `left == right` failed\n  left: 1\n right: 2\n\
             note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n"
        );
        assert!(run.test(0, "tests::adds").unwrap().output().is_empty());
        let summary = run.suites()[0].summary().unwrap();
        assert_eq!((summary.passed, summary.failed, summary.ignored), (1, 1, 2));
        assert_eq!(summary.duration, Some(Duration::from_millis(20)));
    }

    #[test]
    fn several_suites() {
        let run = parse(
            "     Running unittests src/lib.rs (target/debug/deps/store-1234abcd)\n\
             running 1 test\ntest a ... ok\n\
             test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\
             \x20    Running tests/smoke.rs (target/debug/deps/smoke-99aa)\n\
             running 1 test\ntest a ... ok\n\
             test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.50s\n\
             \x20  Doc-tests store\n\nrunning 0 tests\n",
        );
        let names: Vec<_> = run.suites().iter().map(Suite::name).collect();
        assert_eq!(names, ["store", "smoke", "store (doc-tests)"]);
        assert_eq!(run.tests().len(), 2);
        assert_eq!(run.tests()[1].suite(), 1);
        assert_eq!(run.duration(), Some(Duration::from_millis(1500)));
    }

    #[test]
    fn a_panicking_test_binary_without_summary() {
        let run = parse("running 2 tests\ntest a ... ok\n");
        assert!(run.suites()[0].summary().is_none());
        let text: String = status_line(&run, true)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        assert_eq!(text, "Stopped. 1 test passed  1 / 2 tests");
    }

    #[test]
    fn status_line_reads_like_intellij() {
        let run = parse(OUTPUT);
        let line = status_line(&run, true);
        let text: String = line.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(
            text,
            "1 test failed, 1 passed, 2 ignored  4 tests total, 20 ms"
        );
        assert_eq!(line[0].1, StatusTone::Failed);
        assert_eq!(line[2].1, StatusTone::Ignored);
        let passing = parse("running 2 tests\ntest a ... ok\ntest b ... ok\n");
        let text: String = status_line(&passing, false)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        assert_eq!(text, "2 tests passed");
        assert!(status_line(&TestRun::default(), true).is_empty());
        assert_eq!(format_duration(Duration::from_millis(1200)), "1 sec 200 ms");
    }
}
