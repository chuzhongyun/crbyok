-- Disjoint, reproducible aggregates of llm_calls. SQL NULL and '' are distinct.
CREATE TABLE overview_hourly (
    hour_ms INTEGER NOT NULL,
    missing INTEGER NOT NULL CHECK(missing IN (0,1)),
    hash TEXT NOT NULL,
    successes INTEGER NOT NULL CHECK(successes >= 0),
    failures INTEGER NOT NULL CHECK(failures >= 0),
    fresh INTEGER NOT NULL,
    reads INTEGER NOT NULL,
    writes INTEGER NOT NULL,
    output INTEGER NOT NULL,
    real_calls INTEGER NOT NULL CHECK(real_calls >= 0),
    latest TEXT NOT NULL,
    PRIMARY KEY(hour_ms, missing, hash)
) WITHOUT ROWID;
-- The cursor is present only while old rows still need processing.
CREATE TABLE overview_rebuild (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    through_row INTEGER NOT NULL
);
INSERT INTO overview_rebuild(singleton, through_row)
SELECT 1,0 WHERE EXISTS (SELECT 1 FROM llm_calls);
