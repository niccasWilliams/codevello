//! Reading files, in the project and in other repositories: the question about one of those, and
//! what its answer opens.

use super::{stage, AgentEngine, Events, ToolOutcome};
use crate::events::{ApprovalDecision, ApprovalKind};
use codevello_core::{Place, PolicyEngine};
use codevello_llm::ToolCall;
use codevello_tools::{BuiltinTool, Staged};
use std::path::Path;
use std::sync::PoisonError;

impl AgentEngine {
    /// Runs a call that only reads files, after the question about their place if the policy gave
    /// a `reason` for one.
    pub(super) async fn read(
        &self,
        tool: BuiltinTool,
        reason: Option<String>,
        call: &ToolCall,
        events: &Events,
    ) -> ToolOutcome {
        let place = match self.open_place(&tool, reason, call, events).await {
            Ok(place) => place,
            Err(outcome) => return *outcome,
        };
        // Taken after the question: whatever was closed meanwhile is.
        let mut policy = self.policy.read().await.clone();
        if let Some(place) = place {
            policy.allow_reading(&place);
        }
        let tool = by_its_whole_path(tool, &policy);
        if let BuiltinTool::ReadFile { path, .. } = &tool {
            let shown = match &self.open_files {
                Some(open) => Self::unsaved_under(&policy, open.as_ref(), path).await,
                None => None,
            };
            // Before it is read: what is written in between has then not been seen.
            self.saw(&policy, path, shown.as_deref(), |text| {
                tool.read_unsaved(&policy, text)
                    .map_or_else(Vec::new, |page| page.whole)
            });
            if let Some(page) = shown.and_then(|text| tool.read_unsaved(&policy, &text)) {
                return ToolOutcome::ok(page.output.content, page.output.summary);
            }
        }
        match stage(tool, policy).await {
            Ok(Staged::Done(output)) => ToolOutcome::ok(output.content, output.summary),
            Ok(_) => ToolOutcome::blocked("only reading is allowed here"),
            Err(why) => ToolOutcome::failed(why, "Failed"),
        }
    }

    /// Asks the user before `tool` reads in a place outside the project, where the policy gave
    /// `reason` to. Returns the place if the answer was for this call only: for longer ones the
    /// policy knows it by then.
    async fn open_place(
        &self,
        tool: &BuiltinTool,
        reason: Option<String>,
        call: &ToolCall,
        events: &Events,
    ) -> Result<Option<Place>, Box<ToolOutcome>> {
        let Some(reason) = reason else {
            return Ok(None);
        };
        let target = Path::new(tool.target_path().unwrap_or_default());
        let asked = self.policy.read().await.place_to_ask(target);
        let place = match asked {
            Ok(Some(place)) => place,
            // Opened since, by an answer in another window.
            Ok(None) => return Ok(None),
            Err(reason) => return Err(Box::new(ToolOutcome::blocked(&reason))),
        };
        if self.is_refused(&place) {
            return Err(Box::new(refused(&place)));
        }
        let kind = ApprovalKind::ReadElsewhere {
            place: place.clone(),
        };
        match self.ask_approval(reason, call, kind, None, events).await {
            ApprovalDecision::AllowOnce => return Ok(Some(place)),
            ApprovalDecision::AllowForSession => self.policy.write().await.allow_reading(&place),
            ApprovalDecision::AllowAlways => self.policy.write().await.note_readable(&place),
            ApprovalDecision::AllowAlike | ApprovalDecision::Deny => {
                let answer = refused(&place);
                let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
                refused.push(place);
                return Err(Box::new(answer));
            }
        }
        Ok(None)
    }

    fn is_refused(&self, place: &Place) -> bool {
        let refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        refused.contains(place)
    }

    /// The user wrote again, and may have thought better of it.
    pub(super) fn forget_refused_places(&self) {
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        refused.clear();
    }
}

fn refused(place: &Place) -> ToolOutcome {
    let content = format!(
        "The user did not allow reading in `{}`. Go on without it and do not look for another \
         way in; if you cannot, say what you need to know from there.",
        place.root.display()
    );
    ToolOutcome::failed(content, "Not allowed")
}

/// The call with the whole path of what it reads, where that is outside the project. A path like
/// `../sdk/README.md` would pass for one of the project in everything that is said of it.
fn by_its_whole_path(tool: BuiltinTool, policy: &PolicyEngine) -> BuiltinTool {
    let target = tool.target_path().unwrap_or_default();
    match policy.resolve_readable(Path::new(target)) {
        Ok(path) if policy.is_elsewhere(&path) => tool.at(policy.shown_path(&path)),
        _ => tool,
    }
}
