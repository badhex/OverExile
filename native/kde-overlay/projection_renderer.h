#pragma once

#include <QColor>
#include <QImage>
#include <QJsonArray>
#include <QJsonObject>
#include <QPainter>
#include <QPainterPath>
#include <QRadialGradient>
#include <QRectF>
#include <QRegion>
#include <QSize>
#include <QTransform>
#include <algorithm>
#include <cmath>
#include <limits>
#include <optional>
#include <vector>

namespace overexile {

inline double number(const QJsonValue &value)
{
    return value.toDouble(std::numeric_limits<double>::quiet_NaN());
}

inline std::optional<QRectF> jsonRect(const QJsonValue &value)
{
    if (!value.isObject())
        return {};
    const auto o = value.toObject();
    const double x = number(o["x"]), y = number(o["y"]);
    const double w = number(o["width"]), h = number(o["height"]);
    if (!std::isfinite(x) || !std::isfinite(y) || !std::isfinite(w) || !std::isfinite(h)
        || std::abs(x) > 1000000 || std::abs(y) > 1000000
        || w <= 0 || h <= 0 || w > 32768 || h > 32768)
        return {};
    return QRectF(x, y, w, h);
}

inline bool fallbackKind(const QString &kind)
{
    return kind == QStringLiteral("extra") || kind == QStringLiteral("fallback")
        || kind == QStringLiteral("mismatch") || kind == QStringLiteral("offscreen")
        || kind == QStringLiteral("missing") || kind == QStringLiteral("incorrect")
        || kind == QStringLiteral("completed") || kind == QStringLiteral("search")
        || kind == QStringLiteral("next");
}

inline bool differenceKind(const QString &kind)
{
    return kind == QStringLiteral("missing") || kind == QStringLiteral("incorrect");
}

inline QColor projectionColor(const QJsonValue &value, const QString &kind)
{
    const QString s = value.toString();
    if ((s.size() == 7 || s.size() == 9) && s.startsWith('#')) {
        const QColor rgb(s.left(7));
        if (rgb.isValid())
            return rgb;
    }
    if (kind == QStringLiteral("missing")) return QColor(QStringLiteral("#00e5ff"));
    if (kind == QStringLiteral("incorrect")) return QColor(QStringLiteral("#ff3545"));
    if (kind == QStringLiteral("completed")) return QColor(QStringLiteral("#68b8c4"));
    if (kind == QStringLiteral("search")) return QColor(QStringLiteral("#ff6767"));
    return QColor(QStringLiteral("#ffd36c"));
}

// Union in balanced groups instead of repeatedly growing an increasingly
// complicated region. QRegion produces disjoint, integer device-pixel bands.
inline QRegion rectangleUnion(const QRect *first, const QRect *last)
{
    if (first == last)
        return {};
    if (last - first == 1)
        return QRegion(*first);
    const auto middle = first + (last - first) / 2;
    return rectangleUnion(first, middle).united(rectangleUnion(middle, last));
}

inline int pixelBoundary(double position, int limit)
{
    return int(std::clamp(std::ceil(position - .5), 0., double(limit)));
}

inline QRegion powerClipRegion(const QJsonArray &regions, const QRectF &clip, double scale, QSize pixels)
{
    std::vector<QRect> rects;
    rects.reserve(regions.size());
    for (const auto &value : regions) {
        if (const auto rect = jsonRect(value)) {
            const auto r = rect->intersected(clip);
            if (r.isEmpty())
                continue;
            const int left = pixelBoundary(r.left() * scale, pixels.width());
            const int top = pixelBoundary(r.top() * scale, pixels.height());
            const int right = pixelBoundary(r.right() * scale, pixels.width());
            const int bottom = pixelBoundary(r.bottom() * scale, pixels.height());
            if (right > left && bottom > top)
                rects.emplace_back(left, top, right-left, bottom-top);
        }
    }
    return rects.empty() ? QRegion{} : rectangleUnion(rects.data(), rects.data()+rects.size());
}

// A Node Power PNG is mostly transparent. Remember the occupied tile runs
// at source resolution for at most the two cached captures. Per frame the
// runs only cull empty destination bands, never replace/resample the image.
class PowerTileCoverage final {
public:
    std::optional<QRegion> region(const QImage &source, const QRectF &placement,
                                 double sx, double sy, double tx, double ty,
                                 const QRect &bounds)
    {
        if (source.format() != QImage::Format_ARGB32_Premultiplied)
            return {};
        const auto &tiles = lookup(source);
        if (tiles.bypass)
            return {};
        std::vector<QRect> visible;
        visible.reserve(tiles.runs.size());
        const double mx = sx * placement.width() / source.width();
        const double my = sy * placement.height() / source.height();
        const double ox = sx * placement.x() + tx, oy = sy * placement.y() + ty;
        for (const QRect &r : tiles.runs) {
            // Include the filter support on both sides of a tile. Padding
            // in source and destination pixels covers fractional scaling,
            // smooth minification, and rounding of the device-pixel clip.
            const int left=int(std::clamp(std::floor(ox+(r.x()-2)*mx)-2,
                double(bounds.x()),double(bounds.x()+bounds.width())));
            const int right=int(std::clamp(std::ceil(ox+(r.x()+r.width()+2)*mx)+2,
                double(bounds.x()),double(bounds.x()+bounds.width())));
            const int top=int(std::clamp(std::floor(oy+(r.y()-2)*my)-2,
                double(bounds.y()),double(bounds.y()+bounds.height())));
            const int bottom=int(std::clamp(std::ceil(oy+(r.y()+r.height()+2)*my)+2,
                double(bounds.y()),double(bounds.y()+bounds.height())));
            if (left<right && top<bottom)
                visible.emplace_back(left,top,right-left,bottom-top);
        }
        return visible.empty() ? QRegion{} : rectangleUnion(visible.data(),visible.data()+visible.size());
    }

private:
    struct Tiles {
        qint64 key;
        bool bypass = false;
        std::vector<QRect> runs;
    };

    const Tiles &lookup(const QImage &source)
    {
        const qint64 key=source.cacheKey();
        for (const auto &entry:cache_)
            if (entry.key==key)
                return entry;
        if (cache_.size()==2)
            cache_.erase(cache_.begin());
        cache_.push_back(Tiles{key});
        auto &result=cache_.back();
        constexpr int Tile=16;
        qint64 occupied=0;
        for (int y=0; y<source.height(); y+=Tile) {
            const int bottom=std::min(y+Tile,source.height());
            int run=-1;
            for (int x=0;x<source.width();x+=Tile) {
                const int right=std::min(x+Tile,source.width());
                bool nonzero=false;
                for (int row=y;row<bottom && !nonzero;++row) {
                    const auto *p=reinterpret_cast<const QRgb *>(source.constScanLine(row));
                    nonzero=std::any_of(p+x,p+right,[](QRgb pixel){return qAlpha(pixel)!=0;});
                }
                if (nonzero) {
                    if (run<0) run=x;
                    occupied+=qint64(right-x)*(bottom-y);
                } else if (run>=0) {
                    result.runs.emplace_back(run,y,x-run,bottom-y);
                    run=-1;
                }
            }
            if (run>=0)
                result.runs.emplace_back(run,y,source.width()-run,bottom-y);
            if (occupied*2>qint64(source.width())*source.height() || result.runs.size()>2048) {
                // Dense or unusually fragmented images already benefit
                // from the normal union clip without per-frame tile cost.
                result.bypass=true;
                result.runs.clear();
                break;
            }
        }
        return result;
    }

    std::vector<Tiles> cache_;
};

// Conservative tile coverage of the current raster. Damage is coarser than
// the actual alpha; the renderer's full-buffer clear remains unchanged.
class ProjectionDamage final {
public:
    void reset(QSize pixels)
    {
        size_=pixels;
        columns_=(pixels.width()+Tile-1)/Tile;
        rows_=(pixels.height()+Tile-1)/Tile;
        cells_.assign(size_t(columns_)*rows_,0);
        full_=false;
    }
    void full() { full_=true; }
    void mark(QRect rect)
    {
        if (full_) return;
        rect=rect.intersected(QRect(QPoint(),size_));
        if (rect.isEmpty()) return;
        const int left=rect.left()/Tile,right=rect.right()/Tile;
        for(int y=rect.top()/Tile;y<=rect.bottom()/Tile;++y)
            std::fill(cells_.begin()+size_t(y)*columns_+left,
                      cells_.begin()+size_t(y)*columns_+right+1,1);
    }
    void markLogical(QRectF rect,double scale)
    {
        mark(QRectF(rect.x()*scale,rect.y()*scale,rect.width()*scale,rect.height()*scale)
             .toAlignedRect().adjusted(-2,-2,2,2));
    }
    QRegion region() const
    {
        const QRect bounds(QPoint(),size_);
        if (full_) return QRegion(bounds);
        std::vector<QRect> runs;
        for(int y=0;y<rows_;++y) {
            int left=-1;
            for(int x=0;x<=columns_;++x) {
                const bool occupied=x<columns_ && cells_[size_t(y)*columns_+x];
                if(occupied && left<0) left=x;
                if(!occupied && left>=0) {
                    runs.push_back(QRect(left*Tile,y*Tile,(x-left)*Tile,Tile).intersected(bounds));
                    left=-1;
                }
            }
        }
        return runs.empty()?QRegion{}:rectangleUnion(runs.data(),runs.data()+runs.size());
    }
private:
    static constexpr int Tile=64;
    QSize size_;
    int columns_=0,rows_=0;
    bool full_=false;
    std::vector<uchar> cells_;
};

// Only this software raster represents the current projection. Older frames
// never participate in painting; clear the complete alpha buffer before
// composing the single transformed site image and its invisible union mask.
class ProjectionRaster final {
public:
    void clear()
    {
        image_ = {};
        mask_ = {};
        damage_ = {};
    }

    const QImage &image() const { return image_; }
    QRegion damage() const { return damage_.region(); }

    bool render(QSize viewport, qreal dpr, const QJsonObject &projection, const QImage *source)
    {
        constexpr qint64 MaxRasterPixels = 16 * 1024 * 1024;
        constexpr qsizetype MaxShapes = 4096;
        if (viewport.isEmpty() || !std::isfinite(dpr) || dpr <= 0) {
            clear();
            return false;
        }
        const double area = double(viewport.width()) * viewport.height();
        const double scale = std::min(double(dpr), std::sqrt(MaxRasterPixels / area));
        const QSize pixels(std::max(1, int(std::floor(viewport.width() * scale))),
                           std::max(1, int(std::floor(viewport.height() * scale))));
        if (image_.size() != pixels)
            image_ = QImage(pixels, QImage::Format_ARGB32_Premultiplied);
        if (image_.isNull()) {
            clear();
            return false;
        }
        // This is the central invariant: every frame replaces all prior pixels.
        image_.fill(Qt::transparent);
        damage_.reset(pixels);

        QRectF clip(QPointF(0, 0), QSizeF(viewport));
        const auto clipValue = projection.value("clip");
        if (!clipValue.isUndefined() && !clipValue.isNull()) {
            const auto supplied = jsonRect(clipValue);
            if (!supplied)
                return false;
            clip = clip.intersected(*supplied);
        }
        if (clip.isEmpty())
            return true;

        // A draw-only mask can contain disjoint exposed pieces around
        // fixed HUD controls, a tooltip, and site panels. Keep the
        // conservative evidence padding out of this pixel clip.
        std::optional<QRegion> drawRegion;
        const auto regionsValue=projection.value("clip_regions");
        if (!regionsValue.isUndefined()) {
            if (!regionsValue.isArray())
                return false;
            const auto regions=regionsValue.toArray();
            if (regions.size()>MaxShapes)
                return false;
            for (const auto &region:regions)
                if (!jsonRect(region))
                    return false;
            drawRegion=powerClipRegion(regions,clip,scale,pixels);
            if (drawRegion->isEmpty())
                return true;
        }
        auto applyDrawClip=[&](QPainter &painter) {
            if (drawRegion)
                painter.setClipRegion(*drawRegion);
            painter.scale(scale,scale);
            if (!drawRegion)
                painter.setClipRect(clip);
        };

        double sx = 0, sy = 0, tx = 0, ty = 0;
        const auto matrix = projection.value("matrix").toArray();
        const auto sourceRect = jsonRect(projection.value("source_rect"));
        bool hasSource = source && !source->isNull() && sourceRect && matrix.size() == 6;
        if (hasSource) {
            sx = number(matrix[0]); sy = number(matrix[3]);
            tx = number(matrix[4]); ty = number(matrix[5]);
            hasSource = std::isfinite(sx) && std::isfinite(sy)
                && std::isfinite(tx) && std::isfinite(ty)
                && sx > 0 && sx <= 32 && sy > 0 && sy <= 32
                && number(matrix[1]) == 0 && number(matrix[2]) == 0
                && std::abs(tx) < 1000000 && std::abs(ty) < 1000000;
        }
        const bool powerLayer = projection.value("power_layer").toBool(false);
        auto covered = [&](const QPointF &p) {
            if (!hasSource)
                return false;
            const QPointF s((p.x() - tx) / sx, (p.y() - ty) / sy);
            return s.x() >= sourceRect->left() && s.x() < sourceRect->right()
                && s.y() >= sourceRect->top() && s.y() < sourceRect->bottom();
        };

        struct Node { QPointF position; double radius; QColor color; bool fromSource; bool difference; bool ring; int step; };
        struct Path { QPainterPath geometry; double width; QColor color; bool fromSource; bool difference; };
        std::vector<Node> nodes;
        std::vector<Path> paths;
        bool needSource = false;
        const auto nodeArray = projection.value("nodes").toArray();
        const auto pathArray = projection.value("paths").toArray();
        if (nodeArray.size() > MaxShapes || pathArray.size() > MaxShapes)
            return false;

        for (const auto &item : nodeArray) {
            if (!item.isObject())
                continue;
            const auto n = item.toObject();
            const QPointF p(number(n["x"]), number(n["y"]));
            const double r = number(n["r"]);
            const QString kind = n["kind"].toString();
            if (!std::isfinite(p.x()) || !std::isfinite(p.y()) || !std::isfinite(r)
                || r <= 0 || r > 160)
                continue;
            const double margin=drawRegion && (differenceKind(kind)||kind==QStringLiteral("completed")) ? r : 0.;
            if (p.x() < -margin || p.x() > viewport.width()+margin
                || p.y() < -margin || p.y() > viewport.height()+margin)
                continue;
            const bool next = kind == QStringLiteral("next");
            const int step = next ? n["step"].toInt() : 0;
            if (next && (step < 1 || step > 5))
                continue;
            const bool fromSource = !powerLayer && covered(p) && !fallbackKind(kind);
            nodes.push_back({p, r, projectionColor(n["color"], kind), fromSource, differenceKind(kind),
                             kind == QStringLiteral("search") || next, step});
            needSource |= fromSource;
        }

        for (const auto &item : pathArray) {
            if (!item.isObject())
                continue;
            const auto p = item.toObject();
            const auto points = p["points"].toArray();
            const double width = number(p["width"]);
            if (points.size() < 2 || points.size() > 64 || !std::isfinite(width)
                || width <= 0 || width > 64)
                continue;
            QPainterPath geometry;
            bool allCovered = true, valid = true;
            for (qsizetype i = 0; i < points.size(); ++i) {
                const auto xy = points[i].toArray();
                if (xy.size() != 2) {
                    valid = false;
                    break;
                }
                const QPointF point(number(xy[0]), number(xy[1]));
                if (!std::isfinite(point.x()) || !std::isfinite(point.y())
                    || point.x() < -viewport.width() || point.x() > 2.0 * viewport.width()
                    || point.y() < -viewport.height() || point.y() > 2.0 * viewport.height()) {
                    valid = false;
                    break;
                }
                if (i == 0)
                    geometry.moveTo(point);
                else
                    geometry.lineTo(point);
                allCovered &= covered(point);
            }
            if (!valid)
                continue;
            const QString kind = p["kind"].toString();
            if (kind == QStringLiteral("search"))
                continue;
            const bool fromSource = !powerLayer && allCovered && !fallbackKind(kind);
            paths.push_back({geometry, width, projectionColor(p["color"], kind), fromSource, differenceKind(kind)});
            needSource |= fromSource;
        }

        if (needSource) {
            // This legacy composite can touch the entire frame. Keep it on
            // the established full-damage path.
            damage_.full();
            if (mask_.size() != pixels)
                mask_ = QImage(pixels, QImage::Format_ARGB32_Premultiplied);
            if (mask_.isNull())
                return false;
            mask_.fill(Qt::transparent);

            // Copy the site's own canvas bitmap into the requested camera
            // transform. The mask shape itself is never a visible stroke.
            QPainter imagePainter(&image_);
            imagePainter.setRenderHint(QPainter::SmoothPixmapTransform);
            imagePainter.setWorldTransform(QTransform(scale * sx, 0, 0, scale * sy,
                                                       scale * tx, scale * ty));
            imagePainter.drawImage(*sourceRect, *source);
            imagePainter.end();

            QPainter maskPainter(&mask_);
            maskPainter.setRenderHint(QPainter::Antialiasing);
            applyDrawClip(maskPainter);
            maskPainter.setBrush(Qt::white);
            maskPainter.setPen(Qt::NoPen);
            for (const auto &node : nodes)
                if (node.fromSource)
                    maskPainter.drawEllipse(node.position, node.radius, node.radius);
            maskPainter.setBrush(Qt::NoBrush);
            for (const auto &path : paths) {
                if (!path.fromSource)
                    continue;
                maskPainter.setPen(QPen(Qt::white, path.width, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
                maskPainter.drawPath(path.geometry);
            }
            maskPainter.end();

            QPainter composite(&image_);
            composite.setCompositionMode(QPainter::CompositionMode_DestinationIn);
            composite.drawImage(QPoint(0, 0), mask_);
        }

        // Nodes absent from the actual source (or allocation mismatches)
        // receive filled color. Search uses its own hollow outline below.
        QPainter fallback(&image_);
        fallback.setRenderHint(QPainter::Antialiasing);
        applyDrawClip(fallback);
        fallback.setBrush(Qt::NoBrush);
        for (const auto &path : paths) {
            if (path.fromSource)
                continue;
            QColor color(path.color);
            color.setAlpha(path.difference ? 0xc8 : 0x65);
            fallback.setPen(QPen(color, path.width, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
            fallback.drawPath(path.geometry);
            const double half=path.width/2;
            damage_.markLogical(path.geometry.boundingRect().adjusted(-half,-half,half,half),scale);
        }
        fallback.setPen(Qt::NoPen);
        for (const auto &node : nodes) {
            if (node.fromSource || node.ring)
                continue;
            QRadialGradient glow(node.position, node.radius);
            QColor color(node.color);
            color.setAlpha(node.difference ? 0xc8 : 0x66); glow.setColorAt(0, color);
            color.setAlpha(node.difference ? 0x70 : 0x40); glow.setColorAt(.65, color);
            color.setAlpha(0); glow.setColorAt(1, color);
            fallback.setBrush(glow);
            fallback.drawEllipse(node.position, node.radius, node.radius);
            damage_.markLogical(QRectF(node.position.x()-node.radius,node.position.y()-node.radius,
                                     node.radius*2,node.radius*2),scale);
        }
        // Both rings leave the in-game allocation and comparison glyph visible.
        fallback.setBrush(Qt::NoBrush);
        for (const auto &node : nodes) {
            if (!node.ring)
                continue;
            const double width=node.step==1 ? 3. : 2.;
            fallback.setPen(QPen(node.color,width));
            const double radius=std::max(0.,node.radius-width/2);
            fallback.drawEllipse(node.position,radius,radius);
            QRectF bounds(node.position.x()-node.radius,node.position.y()-node.radius,
                          node.radius*2,node.radius*2);
            if (node.step) {
                const QRectF badge(node.position.x()-8,bounds.top()-8,16,16);
                fallback.save();
                fallback.setBrush(node.color);
                fallback.setPen(QColor(QStringLiteral("#19150b")));
                fallback.drawEllipse(badge);
                auto font=fallback.font();
                font.setPixelSize(12);
                font.setBold(true);
                fallback.setFont(font);
                fallback.drawText(badge,Qt::AlignCenter,QString::number(node.step));
                fallback.restore();
                bounds=bounds.united(badge.adjusted(-1,-1,1,1));
            }
            damage_.markLogical(bounds,scale);
        }
        fallback.end();

        // Node power is an already transparent, color-preserving bitmap
        // from the live site's renderer, not a second opaque skill tree.
        // Restrict it to the union of verified visible game-node regions.
        // Paint last so the actual power labels remain legible above the
        // comparison tints without replacing the game's underlying nodes.
        if (powerLayer && hasSource) {
            const auto regions = projection.value("power_clip").toArray();
            if (regions.size() <= MaxShapes) {
                QRegion allowed = powerClipRegion(regions, clip, scale, pixels);
                if (drawRegion)
                    allowed &= *drawRegion;
                if (!allowed.isEmpty()) {
                    if (const auto sparse = powerTiles_.region(*source, *sourceRect,
                            scale*sx,scale*sy,scale*tx,scale*ty,allowed.boundingRect()))
                        allowed &= *sparse;
                }
                if (!allowed.isEmpty()) {
                    QPainter effect(&image_);
                    effect.setRenderHint(QPainter::SmoothPixmapTransform);
                    effect.setClipRegion(allowed);
                    effect.setWorldTransform(QTransform(scale*sx,0,0,scale*sy,scale*tx,scale*ty));
                    effect.drawImage(*sourceRect,*source);
                    for(const auto &rect:allowed) damage_.mark(rect);
                }
            }
        }
        return true;
    }

private:
    QImage image_, mask_;
    PowerTileCoverage powerTiles_;
    ProjectionDamage damage_;
};

} // namespace overexile
