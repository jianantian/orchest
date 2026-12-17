use super::{InputError, Mode, Submission};
use crate::model::ContentBlock;
use crate::session::{SessionEvent, SessionEventKind as K};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Included creates the user turn itself. For a follow-up this is also its work origin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fact {
    Start,
    Accepted { input: Submission, checksum: String },
    Withdrawn { id: String },
    Included { id: String, step: u32 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Accepted,
    Included,
    Withdrawn,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub state: State,
    pub accepted: u64,
    pub work: Option<u64>,
    pub launch: Option<u64>,
    pub step: Option<u32>,
    pub included: Option<u64>,
    pub terminal: Option<u64>,
}
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Inputs {
    pub(crate) records: BTreeMap<String, (Submission, Status)>,
    pub(crate) active: Option<u64>,
    launch: u64,
    terminal: bool,
    settled: bool,
    pub(crate) invalid: bool,
}
impl Inputs {
    pub fn work(&self) -> Option<u64> {
        self.active
    }
    pub fn status(&self, id: &str) -> Option<&Status> {
        self.records.get(id).map(|r| &r.1)
    }
    pub fn queue(&self, mode: Mode) -> Vec<String> {
        let mut rows: Vec<_> = self
            .records
            .values()
            .filter(|(i, s)| i.mode == mode && s.state == State::Accepted)
            .collect();
        rows.sort_by_key(|r| r.1.accepted);
        rows.into_iter().map(|r| r.0.id.clone()).collect()
    }
    pub(crate) fn apply(
        &mut self,
        e: &SessionEvent,
    ) -> Result<Option<Vec<ContentBlock>>, InputError> {
        use InputError::Corrupt;
        let seq = e.seq;
        match &e.kind {
            K::RunStarted { .. } => {
                self.launch = seq;
                self.terminal = false;
            }
            K::StepStarted { .. } => self.settled = false,
            K::InputV1 { fact } => match fact {
                Fact::Start => {
                    if self.active.is_some() || self.launch == 0 {
                        return Err(Corrupt);
                    }
                    self.settled = false;
                    self.active = Some(seq);
                }
                Fact::Accepted { input, checksum } => {
                    if self.records.contains_key(&input.id)
                        || input.checksum().as_ref() != Ok(checksum)
                    {
                        return Err(Corrupt);
                    }
                    let work = match input.mode {
                        Mode::Correction { work } if self.active == Some(work) => Some(work),
                        Mode::FollowUp => None,
                        _ => return Err(Corrupt),
                    };
                    self.records.insert(
                        input.id.clone(),
                        (
                            input.clone(),
                            Status {
                                state: State::Accepted,
                                accepted: seq,
                                work,
                                launch: None,
                                step: None,
                                included: None,
                                terminal: None,
                            },
                        ),
                    );
                }
                Fact::Withdrawn { id } => {
                    let (_, s) = self.records.get_mut(id).ok_or(Corrupt)?;
                    if s.state != State::Accepted {
                        return Err(Corrupt);
                    }
                    s.state = State::Withdrawn;
                    s.terminal = Some(seq);
                }
                Fact::Included { id, step } => {
                    let mode = self.records.get(id).ok_or(Corrupt)?.0.mode.clone();
                    if self.launch == 0 || self.queue(mode.clone()).first() != Some(id) {
                        return Err(Corrupt);
                    }
                    match mode {
                        Mode::FollowUp if self.active.is_none() && self.settled => {
                            self.active = Some(seq);
                            self.terminal = false;
                            self.settled = false;
                        }
                        Mode::Correction { work } if self.active == Some(work) => (),
                        _ => return Err(Corrupt),
                    }
                    let (i, s) = self.records.get_mut(id).ok_or(Corrupt)?;
                    s.work = self.active;
                    s.launch = Some(self.launch);
                    s.step = Some(*step);
                    s.included = Some(seq);
                    s.state = State::Included;
                    return Ok(Some(i.content.clone()));
                }
            },
            K::RunEnded { .. } | K::RunFailed { .. } | K::RunAborted { .. } => {
                if self.terminal && !self.records.is_empty() {
                    return Err(Corrupt);
                }
                self.terminal = true;
                self.settled = true;
                if let Some(work) = self.active.take() {
                    for (_, s) in self
                        .records
                        .values_mut()
                        .filter(|(_, s)| s.work == Some(work) && s.terminal.is_none())
                    {
                        s.state = match e.kind {
                            K::RunEnded { .. } if s.included.is_none() => return Err(Corrupt),
                            K::RunEnded { .. } => State::Completed,
                            K::RunFailed { .. } => State::Failed,
                            _ => State::Cancelled,
                        };
                        s.terminal = Some(seq);
                    }
                }
            }
            _ => (),
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::Role, session::SessionLog};
    #[test]
    fn every_prefix_rebuilds() {
        let mut log = SessionLog::new();
        log.append(K::RunStarted {
            run_id: Default::default(),
            agent_name: "a".into(),
        });
        let input = Submission {
            id: "a".into(),
            role: Role::User,
            mode: Mode::Correction { work: 2 },
            content: vec![ContentBlock::Text("hello".into())],
        };
        for fact in [
            Fact::Start,
            Fact::Accepted {
                checksum: input.checksum().unwrap(),
                input,
            },
            Fact::Included {
                id: "a".into(),
                step: 0,
            },
        ] {
            log.append(K::InputV1 { fact });
            let bytes = serde_json::to_vec(log.events()).unwrap();
            assert_eq!(
                SessionLog::from_events(serde_json::from_slice(&bytes).unwrap())
                    .unwrap()
                    .projection(),
                log.projection()
            );
        }
        assert_eq!(log.messages().len(), 1);
        log.append(K::Compacted { messages: vec![] });
        log.append(K::RunAborted {
            reason: None,
            cancel_reason: None,
        });
        let restored = SessionLog::from_events(log.events().to_vec()).unwrap();
        assert_eq!(
            restored.projection().inputs.status("a").unwrap().state,
            State::Cancelled
        );
        assert!(restored.messages().is_empty());
        log.append(K::InputV1 {
            fact: Fact::Included {
                id: "a".into(),
                step: 0,
            },
        });
        assert!(SessionLog::from_events(log.events().to_vec()).is_err());
    }
}
