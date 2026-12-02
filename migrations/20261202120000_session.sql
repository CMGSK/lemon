-- The account lemon signs back into on launch. One row at most.
CREATE TABLE session (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    instance TEXT NOT NULL,
    token TEXT NOT NULL
);
