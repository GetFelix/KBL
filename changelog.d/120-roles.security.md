Every person route now checks a role ([Roles inside a team](docs/design.md#roles-inside-a-team)). With an org log, a
person with no role in a team is refused there, a token-file person who is not an org admin included. Without an org
log, every person of the token file is an org admin, as before.
