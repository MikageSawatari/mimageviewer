// Promo videos: clicking a thumbnail plays the video large in a modal player.
// Without <dialog> support the thumbnail link opens the MP4 directly.
(function () {
  var thumbs = document.querySelectorAll('.video-thumb');
  if (!thumbs.length) return;
  if (typeof HTMLDialogElement !== 'function' ||
      typeof HTMLDialogElement.prototype.showModal !== 'function') return;

  var dialog = document.createElement('dialog');
  dialog.className = 'video-player';
  dialog.setAttribute('aria-labelledby', 'video-player-title');
  dialog.innerHTML =
    '<div class="video-player-head">' +
    '<p class="video-player-title" id="video-player-title"></p>' +
    '<button class="video-player-close" type="button" aria-label="閉じる">×</button>' +
    '</div>' +
    '<video controls playsinline preload="auto"></video>';
  document.body.appendChild(dialog);

  var title = dialog.querySelector('.video-player-title');
  var video = dialog.querySelector('video');
  var opener = null;

  function open(link) {
    opener = link;
    title.textContent = link.getAttribute('data-video-title') || '';
    video.setAttribute('aria-label', title.textContent + '（動画）');
    video.src = link.href;
    dialog.showModal();
    var played = video.play();
    if (played && typeof played.catch === 'function') played.catch(function () {});
  }

  dialog.addEventListener('close', function () {
    video.pause();
    video.removeAttribute('src');
    video.load();
    if (opener) opener.focus();
    opener = null;
  });
  dialog.querySelector('.video-player-close').addEventListener('click', function () {
    dialog.close();
  });
  // A click on the dark area around the player (the dialog itself, not its content) closes it.
  dialog.addEventListener('click', function (event) {
    if (event.target === dialog) dialog.close();
  });

  thumbs.forEach(function (link) {
    link.addEventListener('click', function (event) {
      if (event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      open(link);
    });
  });
})();
