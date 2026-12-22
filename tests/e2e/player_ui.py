MEDIA_KEYS = """(() => {
    const session = navigator.mediaSession;
    const register = session.setActionHandler.bind(session);
    window.mediaKeys = {};
    session.setActionHandler = (action, handler) => {
        register(action, handler);
        mediaKeys[action] = handler;
    };
})()"""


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
