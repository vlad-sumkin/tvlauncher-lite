(function () {
    if (window.__tvlauncherLampaBridge) return;
    window.__tvlauncherLampaBridge = true;

    var lastKey = '';

    function readLaunchParams(detail) {
        if (detail && typeof detail === 'object') return detail;
        try {
            var raw = window.PalmSystem && window.PalmSystem.launchParams;
            if (!raw) return null;
            return typeof raw === 'string' ? JSON.parse(raw) : raw;
        } catch (e) {
            return null;
        }
    }

    function openCard(card) {
        if (!card || !card.id || !window.Lampa || !Lampa.Activity) return;
        var method = card.method || (card.name || card.first_air_date ? 'tv' : 'movie');
        var source = card.source || 'tmdb';
        var key = method + ':' + card.id + ':' + Date.now();
        if (lastKey && lastKey.indexOf(method + ':' + card.id + ':') === 0) {
            var prevTs = Number(lastKey.split(':')[2] || 0);
            if (Date.now() - prevTs < 1500) return;
        }
        lastKey = key;
        try {
            Lampa.Activity.push({
                url: '',
                component: 'full',
                id: card.id,
                method: method,
                card: card,
                source: source
            });
        } catch (e) {
            console.warn('[tvlauncher-bridge] Activity.push failed:', e);
        }
    }

    function handleParams(params) {
        if (!params || !params.lampaCard) return;
        var card = params.lampaCard;
        if (window.Lampa && Lampa.Activity && window.Lampa.Listener) {
            var tried = false;
            var fire = function () {
                if (tried) return;
                tried = true;
                setTimeout(function () { openCard(card); }, 120);
            };
            if (document.querySelector('.head, .activity--active')) {
                fire();
            } else {
                Lampa.Listener.follow('app', function (ev) {
                    if (ev.type === 'ready') fire();
                });
                setTimeout(fire, 4000);
            }
        } else {
            var retries = 0;
            var timer = setInterval(function () {
                retries += 1;
                if (window.Lampa && Lampa.Activity) {
                    clearInterval(timer);
                    openCard(card);
                } else if (retries > 40) {
                    clearInterval(timer);
                }
            }, 250);
        }
    }

    document.addEventListener('webOSRelaunch', function (e) {
        handleParams(readLaunchParams(e && e.detail));
    });

    var initial = readLaunchParams(null);
    if (initial && initial.lampaCard) {
        setTimeout(function () { handleParams(initial); }, 300);
    }
})();
