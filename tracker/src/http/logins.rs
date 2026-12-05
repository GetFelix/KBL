//! The person routes of the upstream login mapping
//! (docs/design/feature-spaces.md#upstream). A person maps their own login by
//! proving it upstream; an org admin may map one without a proof. Whether a
//! mapped person may decide is read when a command arrives, not here.

use kbl_core::org::Role;

use super::features::{not_member, role_of};
use super::*;
use crate::tracker::logins::Account;

fn default_source() -> String {
    "github".into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MapBody {
    #[serde(default = "default_source")]
    source: String,
    /// What the mapping shows. Never matched: logins are renamed and reused.
    login: String,
    /// Another person's mapping: an org admin only, and with no proof.
    person: Option<Key>,
    /// The account's numeric id upstream, which a vouch must name. For GitHub:
    /// `gh api users/<login> --jq .id`.
    user_id: Option<u64>,
}

/// `POST /v1/work/logins`. For the caller's own login it starts a challenge
/// and answers with the code once. With `person` it is an org admin's mapping.
pub(super) async fn map<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<MapBody>,
) -> Response {
    let (me, role) = match role_of(&call, &headers) {
        Ok(found) => found,
        Err(res) => return *res,
    };
    let done = match b.person {
        Some(person) if person != me => {
            if role < Role::OrgAdmin {
                return refused(
                    StatusCode::FORBIDDEN,
                    "only an org admin maps another person's login",
                    "org_admin_only",
                );
            }
            if !call.teams.is_member(&call.team, &person) {
                return not_member();
            }
            // A login alone could be someone else's tomorrow.
            let Some(user_id) = b.user_id.filter(|id| *id != 0) else {
                return refused(
                    StatusCode::BAD_REQUEST,
                    "a vouch names the account's numeric id (user_id), not just its login",
                    "user_id_required",
                );
            };
            call.keyed(
                rk,
                call.tracker()
                    .login_vouch(me, person, b.source, user_id, &b.login),
            )
            .await
        }
        _ => {
            call.keyed(rk, call.tracker().login_challenge(me, b.source, &b.login))
                .await
        }
    };
    reply(done)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RemoveBody {
    #[serde(default = "default_source")]
    source: String,
    /// The mapping's account id, or the login it shows when no two show the same.
    user_id: Option<u64>,
    login: Option<String>,
}

/// `POST /v1/work/logins/remove`: the mapped person or an org admin.
pub(super) async fn remove<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(b, rk): Keyed<RemoveBody>,
) -> Response {
    let (me, role) = match role_of(&call, &headers) {
        Ok(found) => found,
        Err(res) => return *res,
    };
    let who = match (b.user_id, b.login.as_deref()) {
        (Some(id), _) => Account::Id(id),
        (None, Some(login)) => Account::Login(login),
        (None, None) => {
            return refused(
                StatusCode::BAD_REQUEST,
                "name the mapping by user_id or login",
                "account_required",
            );
        }
    };
    reply(
        call.keyed(
            rk,
            call.tracker()
                .login_remove(me, role >= Role::OrgAdmin, b.source, who),
        )
        .await,
    )
}

/// `POST /v1/work/logins/get`: the mappings, and the caller's pending challenges.
pub(super) async fn list<B: Broker>(call: Call<B>, headers: HeaderMap) -> Response {
    let (me, _) = match role_of(&call, &headers) {
        Ok(found) => found,
        Err(res) => return *res,
    };
    reply(call.tracker().logins_list(&me).await)
}
