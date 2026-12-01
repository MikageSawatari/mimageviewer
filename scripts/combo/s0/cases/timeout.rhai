// S0 case "timeout": never finishes; the runner must kill it on its deadline.
wait_until(|s| !s.is_fullscreen && s.items_len == 4, 60000);
log("s0-timeout:sleeping");
sleep(600000);
