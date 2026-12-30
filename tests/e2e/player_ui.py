MEDIA_KEYS = """(() => {
    const session = navigator.mediaSession;
    const register = session.setActionHandler.bind(session);
    window.mediaKeys = {};
    session.setActionHandler = (action, handler) => {
        register(action, handler);
        mediaKeys[action] = handler;
    };
})()"""


# Only the Capacitor transport is simulated. Prism registers and removes its own listeners.
MOBILE_COMMANDS = """{
    window.CapacitorCustomPlatform = { name: 'android' };
    const methods = ['removeListener', 'getCarLink', 'setCarSession', 'setCarCredentials',
        'clearCarSession', 'updateNowPlaying', 'clearNowPlaying', 'wipeOfflineVault', 'clearProfilePins', 'secureClear'];
    window.carLinks = [];
    window.nativeCalls = [];
    window.remoteCommands = new Map();
    let callbackId = 0;
    window.Capacitor = {
        PluginHeaders: [{ name: 'PrismNative', methods: [
            { name: 'addListener', rtype: 'callback' }, ...methods.map(name => ({ name, rtype: 'promise' })),
        ] }],
        nativeCallback(plugin, method, args, callback) {
            const id = String(++callbackId);
            if (args.eventName === 'remoteCommand') remoteCommands.set(id, callback);
            return id;
        },
        async nativePromise(plugin, method, args) {
            window.nativeCalls.push(method);
            if (method === 'removeListener') remoteCommands.delete(args.callbackId);
            if (method === 'getCarLink') return { linkKey: window.car?.linkKey ?? null };
            if (method === 'setCarCredentials') {
                window.carLinks.push(args.linkKey);
                window.car = args;
            }
            if (method === 'clearCarSession') window.car = null;
            if (method === 'updateNowPlaying') window.nowPlaying = args;
            if (method === 'clearNowPlaying') {
                window.nowPlaying = null;
                if (window.failClear) throw new Error('No audio service');
            }
        },
    };
}"""


def desktop_key(page, action, **args):
    page.evaluate("detail => window.dispatchEvent(new CustomEvent('prism:media-key', {detail}))",
                  {"action": action, **args})


def check_contrast(page, controls):
    def measure(field):
        return field.evaluate("""async control => {
            await Promise.allSettled(control.getAnimations().map(animation => animation.finished));
            const canvas = document.createElement('canvas').getContext('2d');
            function luminance(value) {
                canvas.clearRect(0, 0, 1, 1);
                canvas.fillStyle = value;
                canvas.fillRect(0, 0, 1, 1);
                const channels = Array.from(canvas.getImageData(0, 0, 1, 1).data);
                if (channels.pop() !== 255) throw Error('Expected an opaque field color');
                const rgb = channels.map(channel => channel / 255)
                    .map(part => part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4);
                return rgb[0] * .2126 + rgb[1] * .7152 + rgb[2] * .0722;
            }
            const style = getComputedStyle(control);
            const ink = luminance(style.color), background = luminance(style.backgroundColor);
            return (Math.max(ink, background) + 0.05) / (Math.min(ink, background) + 0.05);
        }""")

    for theme in ("dark", "light"):
        page.emulate_media(color_scheme=theme, reduced_motion="reduce")
        page.wait_for_function("theme => document.documentElement.dataset.theme === theme", arg=theme)
        for field in controls:
            label = field.get_attribute("aria-label")
            contrast = measure(field)
            assert contrast >= 4.5, (theme, label, contrast)
            print(f"[ok] {theme} {label} contrast {contrast:.1f}:1")


def reveal_video_controls(page):
    """Move over the picture to wake idle controls. Other transports have a fixed header."""
    hidden = page.locator('[data-testid="video-controls"][data-visible="false"]')
    if hidden.count():
        page.get_by_test_id("video-controls").hover(position={"x": 12, "y": 12})
        page.locator('[data-testid="video-controls"][data-visible="true"]').wait_for()


def open_video_settings(page):
    reveal_video_controls(page)
    page.get_by_test_id("video-settings-btn").click()
    page.get_by_role("group", name="Playback settings").wait_for()
