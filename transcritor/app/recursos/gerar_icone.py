# Gera icone.png e icone.ico: balao de fala com ondas de audio. Precisa de Pillow (so para refazer o icone).
from PIL import Image, ImageDraw
def desenho(n):
    k = 8; t = n * k; im = Image.new("RGBA", (t, t), (0, 0, 0, 0)); d = ImageDraw.Draw(im); u = t / 64
    d.rounded_rectangle([3*u, 5*u, 61*u, 49*u], radius=13*u, fill="#1f7a5c")
    d.polygon([(15*u, 45*u), (15*u, 61*u), (32*u, 47*u)], fill="#1f7a5c")
    alturas = [10, 22, 32, 18, 26, 12] if n > 24 else [14, 30, 20]
    largura = 4.4 if n > 24 else 7.5
    passo = 7.8 if n > 24 else 14
    x0 = 32 - passo * (len(alturas) - 1) / 2
    for i, a in enumerate(alturas):
        x = x0 + i * passo
        d.rounded_rectangle([(x - largura/2)*u, (27 - a/2)*u, (x + largura/2)*u, (27 + a/2)*u], radius=largura/2*u, fill="white")
    return im.resize((n, n), Image.LANCZOS)
import os
p = os.path.dirname(os.path.abspath(__file__))
desenho(256).save(p + "/icone.png")
t = [16, 20, 24, 32, 40, 48, 64, 128, 256]
ims = [desenho(n) for n in t]
ims[-1].save(p + "/icone.ico", sizes=[(n, n) for n in t], append_images=ims[:-1])
