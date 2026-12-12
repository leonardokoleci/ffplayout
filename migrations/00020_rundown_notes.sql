-- Operator annotations for rundown items: a free-text note shown under the
-- row title, and an optional color code from the fixed palette
-- (red, orange, amber, lime, cyan, violet). NULL/empty means "not set".
ALTER TABLE rundown_items ADD COLUMN note TEXT;
ALTER TABLE rundown_items ADD COLUMN color TEXT;
