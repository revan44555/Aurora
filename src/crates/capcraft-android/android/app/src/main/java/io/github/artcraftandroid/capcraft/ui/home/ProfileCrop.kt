package io.github.artcraftandroid.capcraft.ui.home

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.media.MediaMetadataRetriever
import android.net.Uri
import java.nio.ByteBuffer
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.artcraftandroid.capcraft.R
import io.github.artcraftandroid.capcraft.ui.Palette
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** The crop screen's words sit on white over the dark wash. */
private fun ink(size: Float, weight: FontWeight = FontWeight.Normal, color: Color = Color.White) =
    TextStyle(color = color, fontSize = size.sp, fontWeight = weight)

/**
 * The profile picture's crop, as the big messengers' own: the picture in a circle,
 * dragged and pinched into place, confirmed as a square the circle ever shows.
 * A still comes back re-made; moving media comes back as the framing the circle
 * keeps, and the motion itself is left untouched.
 */
internal sealed interface ProfileCropResult {
    /** The still picture, re-made as the square the circle showed. */
    data class Still(val bitmap: Bitmap) : ProfileCropResult

    /** The moving media's framing: the zoom about the centre and the slide, as fractions of the view's side. */
    data class Moving(val zoom: Float, val across: Float, val down: Float) : ProfileCropResult
}

@Composable
internal fun ProfileCrop(
    source: Uri,
    moving: Boolean,
    onResult: (ProfileCropResult) -> Unit,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val bitmap by produceState<Bitmap?>(null, source, moving) {
        value = withContext(Dispatchers.IO) {
            runCatching {
                if (moving) {
                    // A video's first frame through the retriever, an animated picture's
                    // first frame through the decoder: the same picture the circle will
                    // frame, at the same shape, so the framing maps one to one.
                    val type = context.contentResolver.getType(source) ?: ""
                    if (type.startsWith("video/")) {
                        val retriever = MediaMetadataRetriever()
                        try {
                            retriever.setDataSource(context, source)
                            retriever.getFrameAtTime(0L, MediaMetadataRetriever.OPTION_CLOSEST_SYNC)
                        } finally {
                            retriever.release()
                        }
                    } else {
                        val bytes = context.contentResolver.openInputStream(source)?.use { it.readBytes() }
                            ?: return@runCatching null
                        ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(bytes)))
                    }
                } else {
                    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                    context.contentResolver.openInputStream(source)?.use {
                        BitmapFactory.decodeStream(it, null, bounds)
                    }
                    if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return@runCatching null
                    var sample = 1
                    while (bounds.outWidth / (sample * 2) >= 2048 || bounds.outHeight / (sample * 2) >= 2048) sample *= 2
                    context.contentResolver.openInputStream(source)?.use {
                        BitmapFactory.decodeStream(it, null, BitmapFactory.Options().apply { inSampleSize = sample })
                    }
                }
            }.getOrNull()
        }
    }
    BackHandler(onBack = onDismiss)

    Box(Modifier.fillMaxSize().background(Color(0xEE0B0D12))) {
        Box(Modifier.fillMaxSize().statusBarsPadding()) {
            // The title, and nothing else, at the top.
            Box(Modifier.fillMaxWidth().height(56.dp), contentAlignment = Alignment.Center) {
                Text(stringResource(R.string.me_profile_picture_cd), style = ink(17f, FontWeight.Medium))
            }

            if (bitmap == null) {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(color = Color.White)
                }
            } else {
                CropCanvas(
                    bitmap = bitmap!!,
                    moving = moving,
                    onResult = onResult,
                    onCancel = onDismiss,
                )
            }
        }
    }
}

/** The circle, the picture under it, the hint, and the confirm row. */
@Composable
private fun CropCanvas(
    bitmap: Bitmap,
    moving: Boolean,
    onResult: (ProfileCropResult) -> Unit,
    onCancel: () -> Unit,
) {
    var zoom by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }

    BoxWithConstraints(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        val side = minOf(maxWidth, 340.dp)
        val density = LocalDensity.current
        val sidePx = with(density) { side.toPx() }

        // The picture is fitted into the square, then zoomed about its centre and slid.
        val k0 = sidePx / maxOf(1f, minOf(bitmap.width, bitmap.height).toFloat())
        val fitted = Fitted(k0, bitmap.width * k0, bitmap.height * k0)

        fun clamp(x: Float, y: Float): Offset {
            val maxX = ((zoom * fitted.width - sidePx) / 2f).coerceAtLeast(0f)
            val maxY = ((zoom * fitted.height - sidePx) / 2f).coerceAtLeast(0f)
            return Offset(x.coerceIn(-maxX, maxX), y.coerceIn(-maxY, maxY))
        }

        val gestures = rememberTransformableState { zoomChange, panChange, _ ->
            zoom = (zoom * zoomChange).coerceIn(1f, 6f)
            offset = clamp(offset.x + panChange.x, offset.y + panChange.y)
        }

        Box(
            Modifier
                .size(side)
                .transformable(gestures),
        ) {
            Image(
                bitmap.asImageBitmap(),
                contentDescription = null,
                contentScale = ContentScale.Fit,
                modifier = Modifier
                    .matchParentSize()
                    .graphicsLayer {
                        scaleX = zoom
                        scaleY = zoom
                        translationX = offset.x
                        translationY = offset.y
                    },
            )
            // The mask: a dark wash with the circle cut out, and a thin ring over the edge.
            Canvas(
                Modifier
                    .matchParentSize()
                    .graphicsLayer(compositingStrategy = CompositingStrategy.Offscreen),
            ) {
                val center = Offset(size.width / 2f, size.height / 2f)
                val radius = size.minDimension / 2f
                drawRect(Color.Black.copy(alpha = 0.55f))
                drawCircle(Color.Black, radius = radius, center = center, blendMode = BlendMode.Clear)
                drawCircle(
                    Color.White.copy(alpha = 0.85f),
                    radius = radius - 1.dp.toPx(),
                    center = center,
                    style = Stroke(1.5.dp.toPx()),
                )
            }
        }

        Text(
            stringResource(R.string.me_crop_hint),
            style = ink(13f, color = Color.White.copy(alpha = 0.75f)),
            modifier = Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = 96.dp),
        )

        Row(
            Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 24.dp, vertical = 24.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(
                Modifier
                    .weight(1f)
                    .height(48.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(Color.White.copy(alpha = 0.14f))
                    .clickable(onClick = onCancel),
                contentAlignment = Alignment.Center,
            ) { Text(stringResource(R.string.common_cancel), style = ink(15f, FontWeight.Medium)) }

            Box(
                Modifier
                    .weight(1f)
                    .height(48.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(Palette.Accent)
                    .clickable {
                        if (moving) {
                            onResult(ProfileCropResult.Moving(zoom, offset.x / sidePx, offset.y / sidePx))
                        } else {
                            cropSquare(bitmap, sidePx, fitted, zoom, offset)?.let { onResult(ProfileCropResult.Still(it)) }
                        }
                    },
                contentAlignment = Alignment.Center,
            ) { Text(stringResource(R.string.crop_confirm), style = ink(15f, FontWeight.Medium)) }
        }
    }
}

/** The picture's fitted geometry: the base scale and the fitted size, in pixels. */
private data class Fitted(val base: Float, val width: Float, val height: Float)

/** The square the circle shows, mapped back onto the bitmap and made 512 px. */
private fun cropSquare(bitmap: Bitmap, sidePx: Float, fitted: Fitted, zoom: Float, offset: Offset): Bitmap? {
    val half = sidePx / 2f
    val qMinX = half - (half + offset.x) / zoom
    val qMaxX = half + (half - offset.x) / zoom
    val qMinY = half - (half + offset.y) / zoom
    val qMaxY = half + (half - offset.y) / zoom
    val left0 = (sidePx - fitted.width) / 2f
    val top0 = (sidePx - fitted.height) / 2f
    val x0 = ((qMinX - left0) / fitted.base).toInt().coerceIn(0, bitmap.width - 1)
    val x1 = ((qMaxX - left0) / fitted.base).toInt().coerceIn(x0 + 1, bitmap.width)
    val y0 = ((qMinY - top0) / fitted.base).toInt().coerceIn(0, bitmap.height - 1)
    val y1 = ((qMaxY - top0) / fitted.base).toInt().coerceIn(y0 + 1, bitmap.height)
    return runCatching {
        val square = Bitmap.createBitmap(bitmap, x0, y0, x1 - x0, y1 - y0)
        Bitmap.createScaledBitmap(square, 512, 512, true)
    }.getOrNull()
}
