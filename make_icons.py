#!/usr/bin/env python3
"""Génère les icônes copy_launcher-{24..256}.png dans icons/ (PIL requis)."""
from PIL import Image, ImageDraw
import os

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "icons")
os.makedirs(OUT, exist_ok=True)
S = 1024
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)

# fond : carré arrondi bleu nuit avec liseré
d.rounded_rectangle([S*0.05, S*0.05, S*0.95, S*0.95], radius=int(S*0.20),
                    fill=(22, 36, 58, 255), outline=(96, 136, 196, 255),
                    width=int(S*0.022))

def tri(cx, cy, w, h, fill):
    d.polygon([(cx - w*0.50, cy - h*0.58), (cx - w*0.50, cy + h*0.58),
               (cx + w*0.62, cy)], fill=fill)

# triangle « copie » en arrière (bleu clair, décalé)
tri(S*0.56, S*0.44, S*0.34, S*0.40, (104, 146, 208, 255))
# triangle play avant (vert)
tri(S*0.42, S*0.57, S*0.34, S*0.40, (74, 222, 128, 255))

for px in (24, 32, 48, 64, 128, 256):
    img.resize((px, px), Image.LANCZOS).save(
        os.path.join(OUT, f"copy_launcher-{px}.png"))
print("icônes générées :", sorted(os.listdir(OUT)))
