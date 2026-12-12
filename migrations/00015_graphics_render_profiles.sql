-- Rendering profiles let channels trade visual work for lower CPU/browser load.
ALTER TABLE config_processing
ADD COLUMN graphics_profile TEXT NOT NULL DEFAULT 'normal' CHECK (graphics_profile IN ('low', 'normal', 'high'));
