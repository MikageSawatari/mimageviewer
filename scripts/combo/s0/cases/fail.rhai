// S0 case "fail": an intended script failure, expected exit 1.
wait_until(|s| !s.is_fullscreen && s.items_len == 4, 60000);
fail("s0-fail: intended failure");
