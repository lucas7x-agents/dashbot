use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::manifest::schema::{CardManifest, CardType};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshSpec {
    pub command: String,
    #[serde(rename = "everySeconds")]
    pub every_seconds: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExistingDashboardCard {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub request: Option<String>,
    #[serde(default, rename = "type")]
    pub card_type: Option<CardType>,
    pub cols: u8,
    pub rows: u8,
    #[serde(default)]
    pub refresh: Option<RefreshSpec>,
    #[serde(default)]
    pub position: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum PlanAction {
    Add {
        card_id: String,
        title: String,
        request: String,
        #[serde(rename = "type")]
        card_type: CardType,
        cols: u8,
        rows: u8,
        #[serde(skip_serializing_if = "Option::is_none")]
        refresh: Option<RefreshSpec>,
        position: usize,
    },
    Update {
        existing_id: String,
        card_id: String,
        title: String,
        request: String,
        #[serde(rename = "type")]
        card_type: CardType,
        #[serde(skip_serializing_if = "Option::is_none")]
        refresh: Option<RefreshSpec>,
    },
    Resize {
        existing_id: String,
        card_id: String,
        cols: u8,
        rows: u8,
    },
    Move {
        existing_id: String,
        card_id: String,
        position: usize,
    },
    Remove {
        existing_id: String,
        card_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashboardPlan {
    pub repo_root: PathBuf,
    pub binary_path: PathBuf,
    pub actions: Vec<PlanAction>,
}

pub fn build_refresh_command(binary_path: &Path, repo_root: &Path, card_id: &str) -> String {
    format!(
        "{} --root {} collect --card {card_id}",
        binary_path.display(),
        repo_root.display()
    )
}

fn extract_card_id_from_command(command: &str) -> Option<String> {
    let tokens: Vec<&str> = command.split_whitespace().collect();
    for pair in tokens.windows(2) {
        if pair[0] == "--card" && !pair[1].is_empty() {
            return Some(pair[1].trim_matches(|c| c == '"' || c == '\'').to_string());
        }
    }
    None
}

fn extract_managed_card_id(card: &ExistingDashboardCard) -> Option<String> {
    card.refresh
        .as_ref()
        .and_then(|r| extract_card_id_from_command(&r.command))
}

pub fn build_plan(
    manifest: &CardManifest,
    repo_root: &Path,
    binary_path: &Path,
    current: Option<&[ExistingDashboardCard]>,
) -> DashboardPlan {
    let mut actions = Vec::new();
    let enabled_cards: Vec<_> = manifest.cards.iter().filter(|c| c.enabled).collect();

    let Some(existing_cards) = current else {
        for (pos, card) in enabled_cards.iter().enumerate() {
            let refresh = if card.is_refresh_enabled() {
                Some(RefreshSpec {
                    command: build_refresh_command(binary_path, repo_root, &card.id),
                    every_seconds: card.effective_refresh_seconds(&manifest.defaults),
                })
            } else {
                None
            };
            actions.push(PlanAction::Add {
                card_id: card.id.clone(),
                title: card.title.clone(),
                request: card.request.clone(),
                card_type: card.card_type,
                cols: card.layout.cols,
                rows: card.layout.rows,
                refresh,
                position: pos,
            });
        }
        return DashboardPlan {
            repo_root: repo_root.to_path_buf(),
            binary_path: binary_path.to_path_buf(),
            actions,
        };
    };

    let mut by_managed_id: HashMap<String, &ExistingDashboardCard> = HashMap::new();
    for existing in existing_cards {
        if let Some(cid) = extract_managed_card_id(existing) {
            by_managed_id.insert(cid, existing);
        }
    }

    let mut matched_existing_ids: HashSet<&str> = HashSet::new();
    let mut enabled_ids: HashSet<&str> = HashSet::new();

    for (pos, card) in enabled_cards.iter().enumerate() {
        enabled_ids.insert(card.id.as_str());
        let desired_refresh = if card.is_refresh_enabled() {
            Some(RefreshSpec {
                command: build_refresh_command(binary_path, repo_root, &card.id),
                every_seconds: card.effective_refresh_seconds(&manifest.defaults),
            })
        } else {
            None
        };

        let matched = by_managed_id.get(&card.id).copied().or_else(|| {
            if desired_refresh.is_none() {
                existing_cards.iter().find(|e| {
                    extract_managed_card_id(e).is_none()
                        && !matched_existing_ids.contains(e.id.as_str())
                        && e.title == card.title
                })
            } else {
                None
            }
        });

        if let Some(existing) = matched {
            matched_existing_ids.insert(existing.id.as_str());

            let metadata_changed = existing.title != card.title
                || existing.request.as_deref() != Some(card.request.as_str())
                || existing.card_type != Some(card.card_type)
                || existing.refresh != desired_refresh;

            if metadata_changed {
                actions.push(PlanAction::Update {
                    existing_id: existing.id.clone(),
                    card_id: card.id.clone(),
                    title: card.title.clone(),
                    request: card.request.clone(),
                    card_type: card.card_type,
                    refresh: desired_refresh,
                });
            }

            if existing.cols != card.layout.cols || existing.rows != card.layout.rows {
                actions.push(PlanAction::Resize {
                    existing_id: existing.id.clone(),
                    card_id: card.id.clone(),
                    cols: card.layout.cols,
                    rows: card.layout.rows,
                });
            }

            if existing.position != Some(pos) {
                actions.push(PlanAction::Move {
                    existing_id: existing.id.clone(),
                    card_id: card.id.clone(),
                    position: pos,
                });
            }
        } else {
            actions.push(PlanAction::Add {
                card_id: card.id.clone(),
                title: card.title.clone(),
                request: card.request.clone(),
                card_type: card.card_type,
                cols: card.layout.cols,
                rows: card.layout.rows,
                refresh: desired_refresh,
                position: pos,
            });
        }
    }

    for existing in existing_cards {
        if let Some(managed_id) = extract_managed_card_id(existing) {
            if !enabled_ids.contains(managed_id.as_str()) {
                actions.push(PlanAction::Remove {
                    existing_id: existing.id.clone(),
                    card_id: managed_id,
                });
            }
        }
    }

    DashboardPlan {
        repo_root: repo_root.to_path_buf(),
        binary_path: binary_path.to_path_buf(),
        actions,
    }
}

#[derive(Deserialize)]
struct WrappedDashboardList {
    cards: Vec<ExistingDashboardCard>,
}

pub fn parse_current_dashboard_json(raw: &str) -> Result<Vec<ExistingDashboardCard>, String> {
    if let Ok(cards) = serde_json::from_str::<Vec<ExistingDashboardCard>>(raw) {
        return Ok(cards);
    }
    serde_json::from_str::<WrappedDashboardList>(raw)
        .map(|w| w.cards)
        .map_err(|err| format!("failed to parse current dashboard JSON: {err}"))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chart: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum HydratedPlanAction {
    Add {
        card_id: String,
        title: String,
        request: String,
        #[serde(rename = "type")]
        card_type: CardType,
        cols: u8,
        rows: u8,
        #[serde(skip_serializing_if = "Option::is_none")]
        refresh: Option<RefreshSpec>,
        position: usize,
        #[serde(flatten)]
        content: CardContent,
    },
    Update {
        existing_id: String,
        card_id: String,
        title: String,
        request: String,
        #[serde(rename = "type")]
        card_type: CardType,
        #[serde(skip_serializing_if = "Option::is_none")]
        refresh: Option<RefreshSpec>,
        #[serde(flatten)]
        content: CardContent,
    },
    Resize {
        existing_id: String,
        card_id: String,
        cols: u8,
        rows: u8,
    },
    Move {
        existing_id: String,
        card_id: String,
        position: usize,
    },
    Remove {
        existing_id: String,
        card_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HydratedDashboardPlan {
    pub repo_root: PathBuf,
    pub binary_path: PathBuf,
    pub actions: Vec<HydratedPlanAction>,
}

pub fn parse_collected_content(card_type: CardType, raw_output: &str) -> CardContent {
    let trimmed = raw_output.trim_end();
    match card_type {
        CardType::Chart => CardContent {
            chart: Some(trimmed.to_string()),
            ..Default::default()
        },
        CardType::Number => {
            let mut lines = trimmed.lines();
            let number = lines
                .next()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let caption = lines
                .next()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            CardContent {
                number,
                caption,
                ..Default::default()
            }
        }
        CardType::Text => CardContent {
            text: Some(trimmed.to_string()),
            ..Default::default()
        },
    }
}

pub fn hydrate_plan<F, E>(
    plan: DashboardPlan,
    mut collect_fn: F,
) -> Result<HydratedDashboardPlan, E>
where
    F: FnMut(&str) -> Result<String, E>,
{
    let mut actions = Vec::with_capacity(plan.actions.len());
    for action in plan.actions {
        let hydrated = match action {
            PlanAction::Add {
                card_id,
                title,
                request,
                card_type,
                cols,
                rows,
                refresh,
                position,
            } => {
                let raw = collect_fn(&card_id)?;
                let content = parse_collected_content(card_type, &raw);
                HydratedPlanAction::Add {
                    card_id,
                    title,
                    request,
                    card_type,
                    cols,
                    rows,
                    refresh,
                    position,
                    content,
                }
            }
            PlanAction::Update {
                existing_id,
                card_id,
                title,
                request,
                card_type,
                refresh,
            } => {
                let raw = collect_fn(&card_id)?;
                let content = parse_collected_content(card_type, &raw);
                HydratedPlanAction::Update {
                    existing_id,
                    card_id,
                    title,
                    request,
                    card_type,
                    refresh,
                    content,
                }
            }
            PlanAction::Resize {
                existing_id,
                card_id,
                cols,
                rows,
            } => HydratedPlanAction::Resize {
                existing_id,
                card_id,
                cols,
                rows,
            },
            PlanAction::Move {
                existing_id,
                card_id,
                position,
            } => HydratedPlanAction::Move {
                existing_id,
                card_id,
                position,
            },
            PlanAction::Remove {
                existing_id,
                card_id,
            } => HydratedPlanAction::Remove {
                existing_id,
                card_id,
            },
        };
        actions.push(hydrated);
    }

    Ok(HydratedDashboardPlan {
        repo_root: plan.repo_root,
        binary_path: plan.binary_path,
        actions,
    })
}
