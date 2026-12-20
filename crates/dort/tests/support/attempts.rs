use dort_core::context::HostContext;

pub fn empty(host: &HostContext) -> bool {
    let path = host.state_dir.join("state.db");
    if !path.exists() {
        return true;
    }
    let db = rusqlite::Connection::open(path).unwrap();
    let table: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'attempts')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    !table
        || db
            .query_row("SELECT count(*) FROM attempts", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
            == 0
}
