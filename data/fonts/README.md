Archivo (https://github.com/Omnibus-Type/Archivo, SIL Open Font License, see LICENSE-Archivo.txt), cut down from the variable font at
https://github.com/google/fonts/tree/main/ofl/archivo to Latin letters and one weight per file:

    fonttools varLib.instancer Archivo.ttf wdth=100 wght=400 -o r.ttf
    pyftsubset r.ttf --unicodes=U+20-17F,U+2010-2026,U+2030-203A,U+20AC,U+2122,U+2190-2193,U+2212 --layout-features='*' --output-file=Archivo-Regular.ttf

Archivo-SemiBold.ttf is the same with wght=600.
