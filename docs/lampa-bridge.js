(function () {
    if (window.__tvlauncherLampaBridge) return;
    window.__tvlauncherLampaBridge = true;

    var lastKey = '';
    var lastTs = 0;

    function readLaunchParams(detail) {
        if (typeof detail === 'string' && detail.trim()) {
            try {
                var parsed = JSON.parse(detail);
                if (parsed && typeof parsed === 'object') return parsed;
            } catch (e) {}
        } else if (detail && typeof detail === 'object') {
            return detail;
        }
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
        var key = method + ':' + card.id;
        var now = Date.now();
        if (lastKey === key && now - lastTs < 1500) return;
        lastKey = key;
        lastTs = now;
        try {
            if (window.Lampa.Modal && typeof Lampa.Modal.close === 'function') Lampa.Modal.close();
        } catch (e) {}
        try {
            if (window.Lampa.Player && typeof Lampa.Player.opened === 'function' && Lampa.Player.opened()) {
                Lampa.Player.close();
            }
        } catch (e) {}
        try {
            Lampa.Activity.push({
                url: '',
                component: 'full',
                id: card.id,
                method: method,
                card: card,
                source: source,
                title: card.title || card.name || ''
            });
        } catch (e) {
            console.warn('[tvlauncher-bridge] Activity.push failed:', e);
        }
    }

    function handleParams(params) {
        if (!params || !params.lampaCard) return;
        var card = params.lampaCard;
        if (window.appready && window.Lampa && Lampa.Activity) {
            setTimeout(function () { openCard(card); }, 150);
            return;
        }
        var fired = false;
        var timer = 0;
        var fire = function () {
            if (fired) return;
            fired = true;
            if (timer) clearInterval(timer);
            setTimeout(function () { openCard(card); }, 250);
        };
        if (window.Lampa && Lampa.Listener && typeof Lampa.Listener.follow === 'function') {
            Lampa.Listener.follow('app', function (ev) {
                if (ev && ev.type === 'ready') fire();
            });
        }
        var retries = 0;
        timer = setInterval(function () {
            retries += 1;
            if (window.appready && window.Lampa && Lampa.Activity) {
                fire();
            } else if (retries >= 40) {
                clearInterval(timer);
                if (window.Lampa && Lampa.Activity) fire();
            }
        }, 250);
    }

    document.addEventListener('webOSRelaunch', function (e) {
        handleParams(readLaunchParams(e && e.detail));
    });

    var initial = readLaunchParams(null);
    if (initial && initial.lampaCard) {
        setTimeout(function () { handleParams(initial); }, 300);
    }
})();
