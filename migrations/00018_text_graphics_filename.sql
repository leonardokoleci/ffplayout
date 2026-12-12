-- Fix up text layers migrated in 00017: layers using clip-filename text keep an
-- empty text (playlist preparation fills it in), plain layers with empty text
-- get a placeholder instead of the regex pattern.
UPDATE config_graphics
SET settings = json_set(
    settings,
    '$.text.text',
    CASE
        WHEN json_extract(settings, '$.text.use_filename') = 1 THEN ''
        ELSE CASE
            WHEN json_extract(settings, '$.text.text') IN (
                '', json_extract(settings, '$.text.filename_regex')
            ) THEN 'Text'
            ELSE json_extract(settings, '$.text.text')
        END
    END
)
WHERE json_extract(settings, '$.source') = 'text://';
