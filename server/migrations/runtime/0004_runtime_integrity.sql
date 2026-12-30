-- A clean receipt is usable only for the exact last generation of this database.
CREATE TABLE runtime_generation (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    generation TEXT NOT NULL
);
