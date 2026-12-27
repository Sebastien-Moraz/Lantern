// Interface icons: the "Lantern" set of the desktop app (src/icons.rs), 1.8 px strokes
// with rounded caps on a 24 grid. The same drawings, so that the two apps look alike.
package app.lantern.tv.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** One stroke (or filled shape) of an icon, as SVG path data. */
internal class IconStroke(val d: String, val filled: Boolean = false, val width: Float = 1.8f)

internal fun rect(x: Float, y: Float, w: Float, h: Float, r: Float, filled: Boolean = false) = IconStroke(
    "M${x + r} ${y}h${w - 2 * r}a$r $r 0 0 1 $r ${r}v${h - 2 * r}a$r $r 0 0 1 -$r ${r}h${-(w - 2 * r)}" +
        "a$r $r 0 0 1 -$r -${r}v${-(h - 2 * r)}a$r $r 0 0 1 $r -${r}z",
    filled,
)

internal fun circle(cx: Float, cy: Float, r: Float) = IconStroke("M${cx - r} ${cy}a$r $r 0 1 0 ${2 * r} 0a$r $r 0 1 0 ${-2 * r} 0")

enum class Icon(private vararg val strokes: IconStroke) {
    Home(IconStroke("M4 11l8-7 8 7v8a1 1 0 0 1-1 1h-4v-6H9v6H5a1 1 0 0 1-1-1z")),
    Logo(
        IconStroke("M9.5 6a2.5 2.5 0 0 1 5 0"),
        rect(6f, 6f, 12f, 12f, 2.5f),
        IconStroke("M8.5 20h7"),
        IconStroke("M10.4 9.4v5.2l4.5-2.6z", filled = true),
    ),
    Search(circle(11f, 11f, 6.5f), IconStroke("M16 16l4.5 4.5")),
    Film(rect(3.5f, 4.5f, 17f, 15f, 2f), IconStroke("M8 4.5v15M16 4.5v15M3.5 9.5H8M3.5 14.5H8M16 9.5h4.5M16 14.5h4.5")),
    Tv(rect(3f, 5f, 18f, 12f, 2f), IconStroke("M8 21h8M12 17v4")),
    Star(IconStroke("M12 3.5l2.6 5.4 5.9.8-4.3 4.1 1 5.8-5.2-2.8-5.2 2.8 1-5.8L3.5 9.7l5.9-.8z")),
    StarFilled(IconStroke("M12 3.5l2.6 5.4 5.9.8-4.3 4.1 1 5.8-5.2-2.8-5.2 2.8 1-5.8L3.5 9.7l5.9-.8z", filled = true)),
    Heart(IconStroke("M12 19.5l-7-6.8a4.4 4.4 0 0 1 6.2-6.2l.8.8.8-.8a4.4 4.4 0 0 1 6.2 6.2z")),
    Folder(IconStroke("M3.5 7a2 2 0 0 1 2-2h4l2 2.5h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z")),
    Playlist(IconStroke("M4 6h16M4 11h16M4 16h7"), IconStroke("M15 14v6.5l5-3.25z", filled = true)),
    Play(IconStroke("M8 5.2v13.6a.6.6 0 0 0 .9.5l11-6.8a.6.6 0 0 0 0-1L8.9 4.7a.6.6 0 0 0-.9.5z", filled = true)),
    Pause(rect(6f, 5f, 4.2f, 14f, 1f, filled = true), rect(13.8f, 5f, 4.2f, 14f, 1f, filled = true)),
    Subtitles(rect(3f, 5f, 18f, 14f, 2.5f), IconStroke("M7 15h4M13.5 15H17M7 11.5h2.5M12 11.5h5")),
    Settings(IconStroke("M4 7h9M17 7h3M4 17h3M11 17h9"), circle(15f, 7f, 2f), circle(9f, 17f, 2f)),
    Add(IconStroke("M12 5v14M5 12h14")),
    Check(IconStroke("M5 12.5l4.5 4.5L19 7.5")),
    Next(IconStroke("M6 5.5v13l9-6.5z", filled = true), IconStroke("M18 5.5v13")),
    Stats(IconStroke("M3 12h4l2.5-6 4 12 2.5-6h5")),
    Eye(IconStroke("M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"), circle(12f, 12f, 2.8f)),
    Retry(IconStroke("M19.5 12a7.5 7.5 0 1 1-2.4-5.5"), IconStroke("M20 4v4.5h-4.5")),
    Restart(IconStroke("M4.5 12a7.5 7.5 0 1 0 2.4-5.5"), IconStroke("M4 4v4.5h4.5")),
    Back10(IconStroke("M4.5 12a7.5 7.5 0 1 0 2.4-5.5"), IconStroke("M4 4v4.5h4.5"), IconStroke("M9.6 11.3l1.1-.8v5", width = 1.4f), IconStroke("M12.45 12.9a1.45 2.35 0 1 0 2.9 0a1.45 2.35 0 1 0 -2.9 0", width = 1.4f)),
    Fwd10(IconStroke("M19.5 12a7.5 7.5 0 1 1-2.4-5.5"), IconStroke("M20 4v4.5h-4.5"), IconStroke("M9.6 11.3l1.1-.8v5", width = 1.4f), IconStroke("M12.45 12.9a1.45 2.35 0 1 0 2.9 0a1.45 2.35 0 1 0 -2.9 0", width = 1.4f)),
    Audio(IconStroke("M5 10v4M9 6v12M13 9v6M17 4v16M21 10v4")),
    Volume(IconStroke("M4 9.5v5h3.5l4.5 4v-13l-4.5 4z"), IconStroke("M15.5 9a4.2 4.2 0 0 1 0 6M18 6.5a8 8 0 0 1 0 11")),
    Hd(rect(3f, 6f, 18f, 12f, 2.5f), IconStroke("M7 9.5v5M10.5 9.5v5M7 12h3.5M13.5 9.5v5h1.5a2.5 2.5 0 0 0 0-5z")),
    Sort(IconStroke("M7 5v14M3.5 15.5L7 19l3.5-3.5M17 19V5M13.5 8.5L17 5l3.5 3.5")),
    Filter(IconStroke("M4 5.5h16l-6.2 7.3v5.4l-3.6 1.8v-7.2z")),
    Warning(IconStroke("M12 4l9 15.5H3z"), IconStroke("M12 10v4.5M12 17.2v.3")),
    Users(
        circle(9f, 8.5f, 3.5f),
        IconStroke("M2.5 19.5a6.5 6.5 0 0 1 13 0"),
        IconStroke("M15.5 5.3a3.5 3.5 0 0 1 0 6.4M18 14.2a6.5 6.5 0 0 1 3.5 5.3"),
    ),
    ChevronRight(IconStroke("M9.5 6l6 6-6 6")),

    /** Signing out (not in the desktop set, drawn the same way). */
    SignOut(IconStroke("M14 4.5h3.5a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H14"), IconStroke("M10 8l-4 4 4 4M6 12h9.5")),
    ;

    /** Drawn white: tinted by `IconView`. */
    val vector: ImageVector by lazy {
        val b = ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f)
        for (s in strokes) {
            val nodes = addPathNodes(s.d)
            if (s.filled) {
                b.addPath(nodes, fill = SolidColor(Color.White))
            } else {
                b.addPath(
                    nodes,
                    stroke = SolidColor(Color.White),
                    strokeLineWidth = s.width,
                    strokeLineCap = StrokeCap.Round,
                    strokeLineJoin = StrokeJoin.Round,
                )
            }
        }
        b.build()
    }
}

@Composable
fun IconView(icon: Icon, size: Dp = 20.dp, color: Color = T1, modifier: Modifier = Modifier) {
    val painter = rememberVectorPainter(icon.vector)
    val filter = remember(color) { ColorFilter.tint(color) }
    Image(painter, null, modifier.size(size), colorFilter = filter)
}
