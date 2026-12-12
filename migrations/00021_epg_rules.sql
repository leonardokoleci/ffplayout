-- Per-channel EPG grouping rules. Used only when exporting an EPG (XMLTV or
-- plain text) from the player; consecutive media items matching the same
-- enabled rule collapse into one programme with the rule title.
ALTER TABLE config_processing ADD COLUMN epg_rules TEXT NOT NULL DEFAULT '{"enable":false,"rules":[]}';
