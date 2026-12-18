use std::collections::HashMap;
use std::ops::Range;

use gpui_kit::SharedString;

use crate::api::{GuildMember, Media, MemberListItem, MemberListOp, MemberListUpdate, MemberRange};
use crate::components::chat::Author;
use crate::components::presence::Presence;
use crate::guild_roles::Roles;

const PAGE: usize = 100;
const MAX_INDEX: usize = 100_000;

pub struct MemberList {
    pub member_count: Option<usize>,
    pub row_count: usize,
    pub ranges: Vec<MemberRange>,
    pub rows: HashMap<usize, Row>,
}

pub enum Row {
    Member(MemberRow),
    Group(GroupRow),
}

pub struct MemberRow {
    /// Named as the guild knows them.
    pub user: Author,
    pub element_id: SharedString,
    pub roles: Vec<String>,
    /// Precomputed highest non-zero role color (0xRRGGBB), refreshed when
    /// `GuildRoles` loads or changes so rendering doesn't re-scan `roles`.
    pub color: Option<u32>,
    pub presence: Presence,
}

pub struct GroupRow {
    pub id: String,
    pub count: usize,
}

impl Default for MemberList {
    fn default() -> Self {
        Self {
            member_count: None,
            row_count: 0,
            ranges: vec![[0, PAGE - 1]],
            rows: HashMap::new(),
        }
    }
}

impl MemberList {
    pub fn is_complete(&self) -> bool {
        self.member_count.is_some()
            && self.rows.len()
                == self
                    .ranges
                    .iter()
                    .map(|&[start, end]| (end + 1).min(self.row_count).saturating_sub(start))
                    .sum::<usize>()
    }

    /// Take a member list update from Fluxer API and update the client side list
    pub fn apply(&mut self, update: MemberListUpdate, media: &Media, roles: &Roles) {
        self.member_count = Some(update.member_count);
        // Fluxer omits large offline groups. Use update.groups instead of member_count.
        self.row_count = update
            .groups
            .into_iter()
            .fold(0usize, |total, group| {
                total.saturating_add(group.count).saturating_add(1)
            })
            .min(MAX_INDEX + 1);
        self.rows.retain(|&index, _| index < self.row_count);

        for op in update.ops {
            // Take only sync ops
            let MemberListOp::Sync {
                range: [start, end],
                items,
            } = op
            else {
                continue;
            };

            if end < start || end > MAX_INDEX || end - start >= PAGE {
                continue;
            }
            for index in start..=end {
                self.rows.remove(&index);
            }

            // Pair items with corresponding rows
            for (index, item) in (start..=end).zip(items) {
                if index >= self.row_count || !contains(&self.ranges, index) {
                    continue;
                }
                let row = match item {
                    MemberListItem::Group(group) => Row::Group(GroupRow {
                        id: group.id,
                        count: group.count,
                    }),
                    MemberListItem::Member(member) => {
                        Row::Member(MemberRow::new(member, media, roles))
                    }
                };
                self.rows.insert(index, row);
            }
        }
    }

    pub fn set_ranges(&mut self, ranges: Vec<MemberRange>) {
        self.rows.retain(|&index, _| contains(&ranges, index));
        self.ranges = ranges;
    }

    pub fn recolor(&mut self, roles: &Roles) {
        for row in self.rows.values_mut() {
            if let Row::Member(member) = row {
                member.color = highest_role_color(&member.roles, roles);
            }
        }
    }
}

impl MemberRow {
    fn new(member: GuildMember, media: &Media, roles: &Roles) -> Self {
        let element_id: SharedString = member.user.id.as_str().to_owned().into();
        let name: SharedString = member.display_name().to_owned().into();
        let avatar = media.avatar(&member.user).map(Into::into);
        let presence = Presence::of(&member);
        let color = highest_role_color(&member.roles, roles);
        Self {
            user: Author {
                id: member.user.id,
                name,
                avatar,
            },
            element_id,
            roles: member.roles,
            color,
            presence,
        }
    }
}

fn highest_role_color(member_roles: &[String], roles: &Roles) -> Option<u32> {
    member_roles
        .iter()
        .filter_map(|id| roles.get(id))
        .filter(|role| role.color != 0)
        .max_by(|a, b| {
            a.position
                .cmp(&b.position)
                .then_with(|| b.id.len().cmp(&a.id.len()))
                .then_with(|| b.id.cmp(&a.id))
        })
        .map(|role| role.color)
}

fn contains(ranges: &[MemberRange], index: usize) -> bool {
    ranges
        .iter()
        .any(|&[start, end]| (start..=end).contains(&index))
}

pub fn viewport_ranges(visible: Range<usize>, row_count: usize) -> Vec<MemberRange> {
    let first = (visible.start / PAGE).saturating_sub(1);
    let last = (visible.end.saturating_sub(1) / PAGE + 1)
        .min(row_count.saturating_sub(1) / PAGE)
        .min(MAX_INDEX / PAGE);
    (first..=last)
        .take(10)
        .map(|page| [page * PAGE, ((page + 1) * PAGE - 1).min(MAX_INDEX)])
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn subscriptions_stay_near_the_viewport_and_within_fluxer_limits() {
        assert_eq!(viewport_ranges(0..20, 1_000), [[0, 99], [100, 199]]);
        assert_eq!(
            viewport_ranges(398..412, 1_000),
            [[200, 299], [300, 399], [400, 499], [500, 599]]
        );
        assert_eq!(
            viewport_ranges(99_995..100_001, 100_001),
            [[99_800, 99_899], [99_900, 99_999], [100_000, 100_000]]
        );
    }

    #[test]
    fn sync_replaces_old_rows_and_uses_groups_for_the_scroll_extent() {
        let media = Media::new("https://media.test");
        let mut list = MemberList::default();
        let member = json!({"member": {
            "user": {"id": "42", "username": "aria"},
            "nick": "Aria L.",
            "presence": {"status": "idle"}
        }});
        let group = json!({"group": {"id": "online", "count": 1}});
        let sync = |items| {
            serde_json::from_value(json!({
                "guild_id": "1", "id": "2", "channel_id": "2", "member_count": 2100,
                "groups": [{"id": "online", "count": 1}],
                "ops": [{"op": "SYNC", "range": [0, 99], "items": items}]
            }))
            .unwrap()
        };
        let roles = Roles::default();
        list.apply(sync(vec![group.clone(), member]), &media, &roles);
        assert_eq!(list.member_count, Some(2100));
        assert_eq!(list.row_count, 2);
        assert!(list.is_complete());
        assert!(matches!(
            &list.rows[&0],
            Row::Group(group) if group.id == "online" && group.count == 1
        ));
        assert!(matches!(
            &list.rows[&1],
            Row::Member(member) if member.user.name.as_ref() == "Aria L." && matches!(member.presence, Presence::Idle)
        ));

        list.apply(sync(vec![group]), &media, &roles);
        assert!(!list.rows.contains_key(&1));
        assert!(!list.is_complete());
    }
}
