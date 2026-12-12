-- Reusable manual graphics templates: a name plus one layer's settings JSON.
CREATE TABLE IF NOT EXISTS config_graphics_templates (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    settings TEXT NOT NULL,
    created TEXT NOT NULL DEFAULT (datetime('now'))
);
