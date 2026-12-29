//! A disposable in-memory application for testing the real batch executor.
//! No permissions, provider, workspace storage, or OS input is involved.
use super::*;
use futures_util::FutureExt;

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    Ignored,
    Changed,
    Moved,
    Dialog,
    Revoked,
    NoEffect,
    Duplicate,
    Delay,
    Slow,
    Reverted,
    EditedBeforeSubmit,
    AlreadyMatches,
}
struct Fixture {
    fault: Fault,
    screen: Screen,
    sends: usize,
    reads: usize,
}
impl Driver for Fixture {
    fn check(&self) -> Result<()> {
        ensure!(!(self.fault == Fault::Revoked && self.sends > 0), "Revoked");
        Ok(())
    }
    async fn read(&mut self) -> Result<Screen> {
        self.reads += 1;
        if (self.fault == Fault::Delay && self.reads == 4)
            || (self.fault == Fault::Slow && self.reads == 9) {
            self.screen.elements[0].value = Value::text("test");
        }
        if self.fault == Fault::Reverted && self.reads == 3 {
            self.screen.elements[0].value = Value::text("");
        }
        if self.fault == Fault::EditedBeforeSubmit && self.sends == 2 {
            self.screen.elements[0].value = Value::text("User revision");
        }
        Ok(self.screen.clone())
    }
    async fn send(&mut self, i: usize, step: &Step) -> Result<()> {
        self.sends += 1;
        if self.fault == Fault::Ignored || (matches!(self.fault,Fault::Delay|Fault::Slow) && i == 0) {
            return Ok(());
        }
        match step.op {
            Op::SetValue => {
                self.screen.elements[i].value = Value::text(step.text.as_deref().unwrap())
            }
            Op::Toggle => self.screen.elements[i].value = Value::Checked(true),
            Op::Invoke if self.fault != Fault::NoEffect => self.screen.labels.push("Saved".into()),
            _ => {}
        }
        if self.fault == Fault::Dialog {
            self.screen.elements.clear();
        }
        Ok(())
    }
    fn wait(&self) {}
}
fn scenario(fault: Fault) -> bool {
    let mut before = Screen::default();
    let mut steps = Vec::new();
    for (i, value) in [
        Value::text(if fault == Fault::AlreadyMatches {
            "test"
        } else {
            ""
        }),
        Value::Checked(false),
        Value::Button,
    ]
    .into_iter()
    .enumerate()
    {
        steps.push(Step {
            element: i + 1,
            op: value.op(),
            text: (i == 0).then(|| "test".into()),
            expect: (i == 2).then(|| "Saved".into()),
        });
        before.line(
            1,
            1,
            "fixture",
            "control",
            Some((format!("control-{i}"), (1, 2, 3, 4), value)),
        );
    }
    let mut test = Fixture {
        fault,
        screen: before.clone(),
        sends: 0,
        reads: 0,
    };
    match fault {
        Fault::Changed => test.screen.elements[1].value = Value::Checked(true),
        Fault::Moved => test.screen.origin = (3, 4),
        Fault::Duplicate => test.screen.elements.push(before.elements[0].clone()),
        _ => {}
    }
    let Some(result) = execute(&mut test, &before, &before.elements, &steps).now_or_never() else {
        return false;
    };
    match fault {
        Fault::Changed | Fault::Duplicate | Fault::Moved => result.is_err() && test.sends == 0,
        Fault::Ignored | Fault::Dialog | Fault::Revoked | Fault::Reverted => {
            test.sends == 1 && result.is_ok_and(|r| r.contains("0/3 confirmed"))
        }
        Fault::NoEffect => test.sends == 3 && result.is_ok_and(|r| r.contains("2/3 confirmed")),
        Fault::EditedBeforeSubmit => test.sends == 2 && !test.screen.labels.iter().any(|v| v == "Saved")
            && result.is_ok_and(|r| r.contains("changed since inspection or confirmation")),
        _ => {
            test.sends == if fault == Fault::AlreadyMatches { 2 } else { 3 }
                && result.is_ok_and(|r| r.contains("3/3 confirmed"))
        }
    }
}
pub(crate) fn run_checks() -> Vec<(&'static str, bool)> {
    use Fault::*;
    [
        ("Field, checkbox and submit", None),
        ("Ignored input", Ignored),
        ("Concurrent edit", Changed),
        ("Moved window", Moved),
        ("New dialog", Dialog),
        ("Access revoked", Revoked),
        ("Unconfirmed submission", NoEffect),
        ("Ambiguous control", Duplicate),
        ("Delayed response", Delay),
        ("Slow redraw without duplicate input", Slow),
        ("Field reverted after input", Reverted),
        ("Previously confirmed field edited before submit", EditedBeforeSubmit),
        ("Skip an unchanged field", AlreadyMatches),
    ]
    .into_iter()
    .map(|(name, f)| (name, scenario(f)))
    .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_background_checks() {
        for (case, ok) in run_checks() {
            assert!(ok, "{case}");
        }
    }
    #[test]
    fn background_uses_exact_controls_and_each_permission() {
        let token = "a".repeat(24);
        let mut step = Step {
            op: Op::SetValue,
            element: 1,
            text: Some("Approved".into()),
            expect: None,
        };
        let action = Action::Background {
            window: "test".into(),
            view: token.clone(),
            steps: vec![step.clone()],
        };
        let call = crate::tools::Call::DesktopControl(action.clone());
        let text = crate::tools::taught(&call);
        let (_, found) = crate::tools::extract(&text);
        assert!(
            matches!(found,Some(Ok(e)) if matches!(e.call,crate::tools::Call::DesktopControl(ref a) if a==&action)),
            "{text}"
        );
        assert!(action.validate().is_ok());
        assert!(validate(&token, &[step.clone(), step.clone()]).is_err());
        step.element = 0;
        assert!(validate(&token, &[step]).is_err());
        if SUPPORTED {
            let mut access = Access {
                enabled: true,
                ..Default::default()
            };
            assert!(access.check(&action).is_ok());
            assert!(
                access
                    .check(&Action::Type {
                        window: "test".into(),
                        text: "hello".into()
                    })
                    .is_err()
            );
            access.type_text = false;
            assert!(access.check(&action).is_err());
            access.type_text = true;
            access.inspect = false;
            assert!(access.check(&action).is_err());
        }
    }
}
