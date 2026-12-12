-- Filename-tag graphics automation rules are stored as JSON per channel.
ALTER TABLE config_processing
ADD COLUMN graphics_automation TEXT NOT NULL DEFAULT '{"enable":false,"rules":[]}';
