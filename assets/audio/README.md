# Head measurements for headphone spatialisation

`mit-kemar.sofa` holds the head-related impulse responses of the KEMAR dummy head
("normal pinna"), measured by Bill Gardner and Keith Martin at the MIT Media Lab in
1994, in the SOFA format as distributed with libmysofa
(<https://github.com/hoene/libmysofa>, `share/MIT_KEMAR_normal_pinna.sofa`).

The measurements are © 1994 MIT Media Laboratory, provided free of charge with no
restriction on use, provided the authors are cited:
Gardner, W. G., and Martin, K. D., "HRTF measurements of a KEMAR", J. Acoust. Soc.
Am., 97(6), 1995. <https://sound.media.mit.edu/resources/KEMAR.html>

Lantern uses it to place the channels of a 5.1 / 7.1 track around the listener when
the sound goes to headphones (`src/audio.rs`).
