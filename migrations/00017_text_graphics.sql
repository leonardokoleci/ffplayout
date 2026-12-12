-- Convert legacy text presets into manual graphics text layers. Layer IDs are
-- offset far beyond normal manual layer IDs so repeated migrations cannot clash.
INSERT INTO config_graphics (channel_id, layer_id, name, settings, running, visible)
SELECT
    c.channel_id,
    10000000 + p.id,
    p.name,
    json_object(
        'at', 0,
        'action', 'take',
        'layer', 10000000 + p.id,
        'source', 'text://',
        'high_quality', 1,
        'position', json_array(0, 0),
        'opacity', p.opacity,
        'z_index', 0,
        'fade_in', p.fade_in_seconds,
        'fade_out', p.fade_out_seconds,
        'text', json_object(
            'text', CASE WHEN p.text = '' THEN p.filename_regex ELSE p.text END,
            'font_family', CASE WHEN p.font_family = '' THEN NULL ELSE p.font_family END,
            'font_weight', p.font_weight,
            'font_size', p.font_size,
            'line_spacing', p.line_spacing,
            'text_color', p.text_color,
            'text_opacity', p.text_opacity,
            'background', CASE
                WHEN p.background_enabled = 1 THEN json_object(
                    'color', p.background_color,
                    'opacity', p.background_opacity,
                    'padding', p.background_padding
                )
                ELSE NULL
            END,
            'scroll', CASE
                WHEN p.scroll_direction != 'none' THEN json_object(
                    'direction', p.scroll_direction,
                    'speed', p.scroll_speed,
                    'repeat', p.scroll_repeat
                )
                ELSE NULL
            END,
            'use_filename', p.use_filename,
            'filename_regex', p.filename_regex
        )
    ),
    CASE WHEN p.persistent THEN 1 ELSE 0 END,
    1
FROM config_text_presets p
JOIN config c ON c.id = p.config_id
LEFT JOIN config_graphics g
    ON g.channel_id = c.channel_id
   AND g.layer_id = 10000000 + p.id
WHERE g.layer_id IS NULL;

DROP TABLE config_text_presets;
