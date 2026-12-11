// Play one promo video at a time: starting a video pauses the others on the page.
document.addEventListener('play', function (event) {
  var started = event.target;
  if (!(started instanceof HTMLVideoElement)) return;
  document.querySelectorAll('video').forEach(function (video) {
    if (video !== started && !video.paused) video.pause();
  });
}, true);
