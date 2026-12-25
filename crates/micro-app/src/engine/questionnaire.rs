use micro_commands::ui::QuestionSpec;
use serde_json::{json, Value};

#[derive(Clone, Default)]
struct Draft {
    selected: Vec<usize>,
    custom: String,
}

#[derive(Clone)]
pub(crate) struct Questionnaire {
    pub(crate) questions: Vec<QuestionSpec>,
    pub(crate) index: usize,
    drafts: Vec<Draft>,
}

impl Questionnaire {
    pub(super) fn new(questions: Vec<QuestionSpec>) -> Self {
        let drafts = (0..questions.len()).map(|_| Draft::default()).collect();
        Self {
            questions,
            index: 0,
            drafts,
        }
    }

    pub(crate) fn edit(&mut self, text: String) {
        if let Some(draft) = self.drafts.get_mut(self.index) {
            if !text.trim().is_empty() {
                draft.selected.clear();
            }
            draft.custom = text;
        }
    }

    pub(crate) fn custom(&self) -> &str {
        self.drafts
            .get(self.index)
            .map_or("", |draft| &draft.custom)
    }

    pub(crate) fn selected(&self, option: usize) -> bool {
        self.drafts
            .get(self.index)
            .is_some_and(|draft| draft.selected.contains(&option))
    }

    pub(crate) fn select(&mut self, option: usize) {
        let Some(question) = self.questions.get(self.index) else {
            return;
        };
        if option >= question.options.len() {
            return;
        }
        let Some(draft) = self.drafts.get_mut(self.index) else {
            return;
        };
        draft.custom.clear();
        if question.multi_select {
            if let Some(index) = draft
                .selected
                .iter()
                .position(|&selected| selected == option)
            {
                draft.selected.remove(index);
            } else {
                draft.selected.push(option);
                draft.selected.sort_unstable();
            }
        } else {
            draft.selected = vec![option];
            self.advance();
        }
    }

    pub(crate) fn answer(&self, index: usize) -> Vec<&str> {
        let Some(draft) = self.drafts.get(index) else {
            return Vec::new();
        };
        let Some(question) = self.questions.get(index) else {
            return Vec::new();
        };
        let custom = draft.custom.trim();
        if !custom.is_empty() {
            return vec![custom];
        }
        draft
            .selected
            .iter()
            .filter_map(|&option| question.options.get(option).map(|opt| opt.label.as_str()))
            .collect()
    }

    pub(crate) fn can_advance(&self) -> bool {
        self.index < self.questions.len() && !self.answer(self.index).is_empty()
    }

    pub(crate) fn advance(&mut self) {
        if self.can_advance() {
            self.index += 1;
        }
    }

    pub(crate) fn back(&mut self) {
        self.index = self.index.saturating_sub(1);
    }

    pub(crate) fn submission(&self) -> Option<Value> {
        if self.index != self.questions.len()
            || (0..self.questions.len()).any(|index| self.answer(index).is_empty())
        {
            return None;
        }
        let answers = self
            .questions
            .iter()
            .enumerate()
            .map(|(index, question)| (&question.id, self.answer(index)))
            .collect::<std::collections::BTreeMap<_, _>>();
        Some(json!({ "answers": answers }))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{forward_question, EngineEvent};
    use super::*;

    #[tokio::test]
    async fn staged_and_ordinary_questions_use_their_own_response_protocols() {
        let (asker, mut requests) = micro_commands::ui_channel();
        let (events, receiver) = async_channel::unbounded();
        let questions = serde_json::from_value(json!([{
            "id": "delivery",
            "question": "Delivery?",
            "options": [{ "label": "Email" }]
        }]))
        .unwrap();
        let asking = tokio::spawn(async move {
            let staged = asker.ask_questions(questions).await;
            let single = asker
                .ask(
                    "confirm",
                    "Continue?",
                    None,
                    vec!["yes".into(), "no".into()],
                )
                .await;
            (staged, single)
        });

        forward_question(requests.recv().await.unwrap(), &events).await;
        let EngineEvent::Question(mut request) = receiver.recv().await.unwrap() else {
            panic!("expected a staged question");
        };
        request.questionnaire.as_mut().unwrap().select(0);
        request.submit_questionnaire();

        forward_question(requests.recv().await.unwrap(), &events).await;
        let EngineEvent::Question(request) = receiver.recv().await.unwrap() else {
            panic!("expected a confirmation");
        };
        assert!(request.questionnaire.is_none());
        request.choose("yes");

        let (staged, single) = asking.await.unwrap();
        assert_eq!(staged, json!({ "answers": { "delivery": ["Email"] } }));
        assert_eq!(single, json!({ "confirmed": true }));
    }

    #[test]
    fn reviews_revises_and_submits_multiple_answers() {
        let mut batch = Questionnaire::new(
            serde_json::from_value(json!([
                { "id": "scope", "question": "Scope?", "options": [{ "label": "Small" }] },
                { "id": "features", "question": "Features?", "multi_select": true,
                  "options": [{ "label": "Search" }, { "label": "Export" }, { "label": "Sync" }] },
            ]))
            .unwrap(),
        );
        assert!(!batch.can_advance());
        batch.select(0);
        batch.select(2);
        batch.select(0);
        batch.select(2);
        batch.select(1);
        assert!(batch.submission().is_none());
        batch.advance();
        assert_eq!(batch.answer(1), ["Search", "Export"]);
        batch.back();
        batch.back();
        batch.edit("  Expanded  ".into());
        batch.advance();
        batch.advance();
        assert_eq!(
            batch.submission().unwrap(),
            json!({
                "answers": { "scope": ["Expanded"], "features": ["Search", "Export"] }
            })
        );
    }
}
