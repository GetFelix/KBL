//! The person routes of the upstream login mapping
//! (docs/design/feature-spaces.md#upstream). A person maps their own login by
//! proving it upstream; an org admin may map one without a proof. Whether a
//! mapped person may decide is read when a command arrives, not here.

use kbl_core::org::Role;

use super::features::{not_member, role_of};
use super::*;

fn default_source() -> String {
    "github".into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MapBody {
    #[serde(default = "default_source")]
    source: String,
    login: String,
    /// Another person's mapping: an org admin only, and with no proof.
    person: Option<Key>,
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
            call.keyed(
                rk,
                call.tracker().login_vouch(me, person, b.source, &b.login),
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
    login: String,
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
    reply(
        call.keyed(
            rk,
            call.tracker()
                .login_remove(me, role >= Role::OrgAdmin, b.source, &b.login),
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
