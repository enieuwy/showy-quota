# A theme is data, never a shell program.
def valid_theme:
  type == "object" and all(to_entries[];
    (.value | type == "string") and
    (if (.key | test("\\ASHOWY_QUOTA_PALETTE_(PRIMARY_(GOOD|WARN|BAD|UNKNOWN)|DIM_(GOOD|WARN|BAD|UNKNOWN)|BG|SURFACE|TRACK|ICON_TEXT|COUNTDOWN|COUNTDOWN_WARN|STALE|ELAPSED|ELAPSED_LONG)\\z"))
     then (.value | test("\\A[0-9a-fA-F]{6}\\z"))
     elif .key == "SHOWY_QUOTA_PALETTE_DIM_SCALE"
     then (.value | test("\\A(0(\\.[0-9]+)?|1(\\.0+)?)\\z"))
     elif .key == "SHOWY_QUOTA_SEVERITY_GLYPHS"
     then (.value | test("\\A(on|off|true|false|1|0)\\z"))
     elif (.key | test("\\ASHOWY_QUOTA_(CAP_LEFT|CAP_RIGHT|STALE_GLYPH|DEGRADED_CLI_GLYPH|ERROR_GLYPH)\\z"))
     then (.value | length <= 16 and (test("[\u0000-\u001f\u007f-\u009f]") | not))
     else false end));
