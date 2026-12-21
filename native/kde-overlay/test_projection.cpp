#include "projection_renderer.h"

#include <QGuiApplication>
#include <QJsonDocument>
#include <QImage>
#include <cstdlib>
#include <iostream>

using overexile::ProjectionRaster;

namespace {
void require(bool condition, const char *message)
{
    if (!condition) {
        std::cerr << message << '\n';
        std::exit(1);
    }
}

void verifyDamage(const ProjectionRaster &raster)
{
    const auto &image=raster.image();
    const QRegion damage=raster.damage();
    for(int y=0;y<image.height();++y) {
        const auto *p=reinterpret_cast<const QRgb *>(image.constScanLine(y));
        for(int x=0;x<image.width();++x)
            require(!qAlpha(p[x]) || damage.contains(QPoint(x,y)),"Nonzero raster pixel escaped conservative damage");
    }
}

QJsonObject object(const char *json)
{
    return QJsonDocument::fromJson(json).object();
}

void verifyRealEffects(const QString &path)
{
    const QImage source=QImage(path).convertToFormat(QImage::Format_ARGB32_Premultiplied);
    require(!source.isNull(),"real power image could not be decoded");
    const QSize viewport(2560,1440);
    const QRectF placement(17.3,-11.9,2480.4,1390.2);
    const QRectF outer(330,85,1840,1300);
    ProjectionRaster raster;
    for (int count : {500,1000}) {
        QJsonArray clips;
        std::vector<uchar> allowed(size_t(viewport.width())*viewport.height(),0);
        for (int n=0;n<count;++n) {
            const double x=350+(n%40)*46.+std::sin(n*1.7)*5+.23;
            const double y=120+(n/40)*(1200./((count+39)/40))+std::cos(n*.9)*5+.37;
            const QRectF r(x-36.2,y-28.4,72.4,40.8);
            clips.append(QJsonObject{{"x",r.x()},{"y",r.y()},{"width",r.width()},{"height",r.height()}});
            const QRectF clipped=r.intersected(outer);
            for (int py=std::max(0,int(std::floor(clipped.top())));py<std::min(viewport.height(),int(std::ceil(clipped.bottom())));++py) {
                for(int px=std::max(0,int(std::floor(clipped.left())));px<std::min(viewport.width(),int(std::ceil(clipped.right())));++px) {
                    if(px+.5>=clipped.left() && px+.5<clipped.right() && py+.5>=clipped.top() && py+.5<clipped.bottom())
                        allowed[size_t(py)*viewport.width()+px]=1;
                }
            }
        }
        for(int pass=0;pass<3;++pass) {
            const double sx=pass==0?1.013:pass==1?.62:1.41;
            const double sy=pass==0?.997:pass==1?.62:1.39;
            const double tx=pass==0?4.3:pass==1?360.:-200.7;
            const double ty=pass==0?-2.1:pass==1?221.:-120.5;
            QImage expected(viewport,QImage::Format_ARGB32_Premultiplied);
            expected.fill(Qt::transparent);
            {
                QPainter painter(&expected);
                painter.setRenderHint(QPainter::SmoothPixmapTransform);
                painter.setWorldTransform(QTransform(sx,0,0,sy,tx,ty));
                painter.drawImage(placement,source);
            }
            const QJsonObject projection{{"matrix",QJsonArray{sx,0,0,sy,tx,ty}},{"power_layer",true},
                {"source_rect",QJsonObject{{"x",placement.x()},{"y",placement.y()},{"width",placement.width()},{"height",placement.height()}}},
                {"clip",QJsonObject{{"x",outer.x()},{"y",outer.y()},{"width",outer.width()},{"height",outer.height()}}},
                {"power_clip",clips},{"nodes",QJsonArray{}},{"paths",QJsonArray{}}};
            require(raster.render(viewport,1,projection,&source),"real power render failed");
            verifyDamage(raster);
            int maxDiff=0,changed=0,visible=0,significantLoss=0,significantCreation=0;
            long long error=0;
            for (int y=0;y<viewport.height();++y) {
                const auto *a=reinterpret_cast<const QRgb *>(raster.image().constScanLine(y));
                const auto *b=reinterpret_cast<const QRgb *>(expected.constScanLine(y));
                for(int x=0;x<viewport.width();++x) {
                    if (!allowed[size_t(y)*viewport.width()+x]) {
                        require(a[x]==0,"real power overlay leaked outside verified node region");
                        continue;
                    }
                    visible+=qAlpha(b[x])!=0;
                    changed+=a[x]!=b[x];
                    int d=std::max({std::abs(qRed(a[x])-qRed(b[x])),std::abs(qGreen(a[x])-qGreen(b[x])),
                        std::abs(qBlue(a[x])-qBlue(b[x])),std::abs(qAlpha(a[x])-qAlpha(b[x]))});
                    maxDiff=std::max(maxDiff,d);error+=d;
                    significantLoss+=qAlpha(b[x])>4 && qAlpha(a[x])==0;
                    significantCreation+=qAlpha(a[x])>4 && qAlpha(b[x])==0;
                }
            }
            std::cout<<"REAL POWER "<<path.toStdString()<<" clips="<<count<<" transform="<<pass
                     <<" visible="<<visible<<" changed="<<changed<<" max_channel_diff="<<maxDiff
                     <<" mean_visible_error="<<double(error)/std::max(1,visible)
                     <<" significantLoss="<<significantLoss<<" significantCreation="<<significantCreation<<'\n';
            // The same Qt sampler can differ slightly at different span
            // starts on a large fractional transform (fixed-point stepping).
            // Reject any opacity leak, meaningful lost/created pixels, or
            // sampling variation beyond the measured 3-in-255 envelope.
            require(significantLoss==0 && significantCreation==0 && maxDiff<=3
                && double(error)/std::max(1,visible)<.6,
                "real power culling altered authentic effect pixels");
        }
    }
}
}

int main(int argc, char **argv)
{
    qputenv("QT_QPA_PLATFORM","offscreen");
    QGuiApplication app(argc, argv);
    QImage source(8, 8, QImage::Format_ARGB32_Premultiplied);
    source.fill(QColor(31, 155, 219));
    ProjectionRaster raster;
    require(raster.render(QSize(100, 60), 1, object(R"JSON({
      "matrix":[1,0,0,1,0,0],
      "source_rect":{"x":0,"y":0,"width":100,"height":60},
      "clip":{"x":10,"y":0,"width":80,"height":60},
      "nodes":[
        {"x":25,"y":25,"r":8,"kind":"site","color":"#ffd36c"},
        {"x":3,"y":25,"r":4,"kind":"site","color":"#ffd36c"},
        {"x":65,"y":40,"r":8,"kind":"extra","color":"#df6464"}
      ],
      "paths":[{"points":[[35,10],[55,10]],"width":4,"kind":"site","color":"#ffd36c"}]
    })JSON"), &source), "first frame failed");
    const auto &first = raster.image();
    require(first.pixelColor(25,25) == QColor(31,155,219),
            "a site node did not preserve actual source pixels");
    require(first.pixelColor(45,10) == QColor(31,155,219),
            "a site path did not preserve actual source pixels");
    require(first.pixelColor(45,25).alpha() == 0,
            "bitmap leaked outside the union mask");
    require(first.pixelColor(3,25).alpha() == 0,
            "pixels leaked outside the supplied clip");
    const QColor fallback = first.pixelColor(65,40);
    require(fallback.red() > fallback.blue() && fallback.alpha() > 0 && fallback.alpha() < 128,
            "mismatch fallback is not a subtle filled glow");

    require(raster.render(QSize(100,60), 1, object(R"JSON({
      "matrix":[1,0,0,1,0,0],
      "source_rect":{"x":0,"y":0,"width":100,"height":60},
      "nodes":[{"x":80,"y":45,"r":5,"kind":"site","color":"#ffd36c"}],
      "paths":[]
    })JSON"), &source), "second frame failed");
    require(raster.image().pixelColor(25,25).alpha() == 0,
            "old node pixels survived pan (ghost trail)");
    require(raster.image().pixelColor(45,10).alpha() == 0,
            "old path pixels survived pan (ghost trail)");
    require(raster.image().pixelColor(65,40).alpha() == 0,
            "old fallback pixels survived pan (ghost trail)");
    require(raster.image().pixelColor(80,45) == QColor(31,155,219),
            "current frame was not drawn");

    require(raster.render(QSize(100,60), 2, object(R"JSON({
      "matrix":[1,0,0,1,0,0],
      "source_rect":{"x":0,"y":0,"width":100,"height":60},
      "nodes":[{"x":30,"y":20,"r":5,"kind":"site","color":"#ffd36c"}],
      "paths":[]
    })JSON"), nullptr), "fallback/DPR frame failed");
    require(raster.image().size() == QSize(200,120),
            "offscreen raster ignored device pixel ratio");
    require(raster.image().pixelColor(60,40).alpha() > 0
            && raster.image().pixelColor(60,40).alpha() < 128,
            "missing site source did not use a fallback glow");
    raster.clear();
    require(raster.image().isNull(), "reset retained a stale image");

    // Actual allocation shows only two strong comparison colors. The
    // user's game icons underneath remain visible through the glow edge.
    require(raster.render(QSize(100,60),1,object(R"JSON({
      "matrix":[1,0,0,1,0,0],"frame_id":null,
      "source_rect":{"x":0,"y":0,"width":100,"height":60},
      "nodes":[{"x":20,"y":15,"r":7,"kind":"missing","color":"#00e5ff"},
               {"x":80,"y":45,"r":7,"kind":"incorrect","color":"#ff3545"}],
      "paths":[{"points":[[20,15],[45,15]],"width":4,"kind":"missing","color":"#00e5ff"},
               {"points":[[55,45],[80,45]],"width":4,"kind":"incorrect","color":"#ff3545"}]
    })JSON"), nullptr), "comparison frame failed");
    const QColor cyan = raster.image().pixelColor(35,15);
    const QColor red = raster.image().pixelColor(65,45);
    require(cyan.alpha() >= 170 && cyan.blue() > 230 && cyan.green() > 200 && cyan.red() < 20,
            "missing connection is not clearly cyan");
    require(red.alpha() >= 170 && red.red() > 230 && red.green() < 75 && red.blue() < 85,
            "incorrect connection is not clearly red");
    require(raster.image().pixelColor(20,15).alpha() >= 155 && raster.image().pixelColor(80,45).alpha() >= 155,
            "comparison nodes are too faint");
    require(raster.image().pixelColor(50,30).alpha() == 0,
            "matching nodes/background must remain untouched");

    // Search is a separate site-like hollow coral ring, not a colored
    // allocation glow or a mask into the captured planner bitmap.
    {
        const QSize searchSize(160,100);
        const auto baseline=object(R"JSON({
          "matrix":[1,0,0,1,0,0],
          "source_rect":{"x":0,"y":0,"width":160,"height":100},
          "nodes":[{"x":45,"y":35,"r":9,"kind":"missing","color":"#00e5ff"},
                   {"x":115,"y":35,"r":9,"kind":"incorrect","color":"#ff3545"}],
          "paths":[]
        })JSON");
        require(raster.render(searchSize,1,baseline,&source),"search baseline render failed");
        const QImage comparison=raster.image().copy();
        auto searched=baseline;
        auto searchNodes=baseline.value("nodes").toArray();
        searchNodes.append(object(R"JSON({"x":45,"y":35,"r":15,"kind":"search","color":"#ff6767"})JSON"));
        searchNodes.append(object(R"JSON({"x":115,"y":35,"r":15,"kind":"search","color":"#ff6767"})JSON"));
        searchNodes.append(object(R"JSON({"x":80,"y":75,"r":15,"kind":"search","color":"#ff6767"})JSON"));
        searched["nodes"]=searchNodes;
        require(raster.render(searchSize,1,searched,&source),"search render failed");
        verifyDamage(raster);
        require(raster.image().pixelColor(80,75).alpha()==0,
                "search must leave the underlying ordinary node untouched");
        require(raster.image().pixelColor(45,35)==comparison.pixelColor(45,35)
                && raster.image().pixelColor(115,35)==comparison.pixelColor(115,35),
                "search obscured a comparison glyph");
        for(const QPoint &p:{QPoint(59,35),QPoint(129,35),QPoint(94,75)}) {
            const auto ring=raster.image().pixelColor(p);
            require(ring.red()>=250 && std::abs(ring.green()-103)<=2
                    && std::abs(ring.blue()-103)<=2 && ring.alpha()>=200,
                    "search does not render a clear coral ring");
        }
        require(raster.image().pixelColor(90,75).alpha()==0
                && raster.image().pixelColor(96,75).alpha()==0,
                "search ring has a filled interior or leaking exterior");
        require(raster.render(searchSize,1,baseline,&source),"search clear failed");
        require(raster.image()==comparison,"clearing search changed comparison pixels");
        auto route=searched;
        searchNodes.append(object(R"JSON({"x":45,"y":35,"r":20,"kind":"next","step":1,"color":"#ffd36c"})JSON"));
        route["nodes"]=searchNodes;
        require(raster.render(searchSize,1,route,&source),"next passive render failed");
        verifyDamage(raster);
        require(raster.image().pixelColor(45,35)==comparison.pixelColor(45,35)
                && raster.image().pixelColor(59,35).green()<130,
                "guidance obscured allocation or search");
        require(raster.image().pixelColor(64,35).green()>190
                && raster.image().pixelColor(50,15).alpha()>200,
                "next passive ring or number badge missing");
        require(raster.render(searchSize,1,baseline,&source)&&raster.image()==comparison,
                "clearing guidance left a stale number");
    }

    {
        const auto custom=object(R"JSON({
          "nodes":[{"x":20,"y":20,"r":8,"kind":"missing","color":"#2244cc"},
                   {"x":60,"y":20,"r":8,"kind":"incorrect","color":"#228844"},
                   {"x":100,"y":20,"r":8,"kind":"completed","color":"#aa3388"},
                   {"x":140,"y":20,"r":15,"kind":"search","color":"#dddd00"}]
        })JSON");
        require(raster.render(QSize(160,40),1,custom,nullptr),"custom highlights failed to render");
        const auto colorAt=[&](int x, const QColor &expected) {
            const auto pixel=raster.image().pixelColor(x,20);
            return pixel.alpha()>55 && std::abs(pixel.red()-expected.red())<=3
                && std::abs(pixel.green()-expected.green())<=3 && std::abs(pixel.blue()-expected.blue())<=3;
        };
        require(colorAt(20,QColor("#2244cc")) && colorAt(60,QColor("#228844"))
                && colorAt(100,QColor("#aa3388")) && colorAt(154,QColor("#dddd00")),
                "projection pixels must use the four requested highlight colors");
        require(raster.image().pixelColor(140,20).alpha()==0,"custom search ring must stay hollow");
    }

    // A multi-vertex comparison must follow the curve, not fill its chord.
    // This is the same bounded polyline format used for resolved orbits.
    {
        const auto curved=object(R"JSON({
          "clip_regions":[{"x":0,"y":0,"width":160,"height":100}],
          "nodes":[],"paths":[{"points":[[20,80],[24,57],[38,38],[57,24],
            [80,20],[103,24],[122,38],[136,57],[140,80]],
            "width":5,"kind":"missing","color":"#00e5ff"}]
        })JSON");
        require(raster.render(QSize(160,100),1,curved,nullptr),"curved comparison render failed");
        require(raster.image().pixelColor(80,20).alpha()>170
                && raster.image().pixelColor(80,80).alpha()==0,
                "curved comparison must paint its arc instead of its chord");
    }

    // Draw-only disjoint visible regions preserve path/glow fragments at
    // HUD boundaries and around a tooltip. Confirmed comparison centers
    // may leave the viewport while part of their glow remains visible.
    {
        const QSize clippedSize(160,100);
        const auto clipped=object(R"JSON({
          "clip_regions":[
            {"x":0,"y":0,"width":160,"height":20},
            {"x":0,"y":20,"width":60,"height":20},
            {"x":100,"y":20,"width":60,"height":20},
            {"x":0,"y":40,"width":160,"height":20},
            {"x":40,"y":60,"width":80,"height":37}
          ],
          "nodes":[{"x":80,"y":-4,"r":8,"kind":"missing","color":"#00e5ff"},
                   {"x":38,"y":80,"r":12,"kind":"incorrect","color":"#ff3545"}],
          "paths":[{"points":[[25,44],[25,83]],"width":6,"kind":"incorrect","color":"#ff3545"},
                   {"points":[[20,30],[140,30]],"width":6,"kind":"missing","color":"#00e5ff"},
                   {"points":[[80,70],[80,112]],"width":6,"kind":"missing","color":"#00e5ff"}]
        })JSON");
        require(raster.render(clippedSize,1,clipped,nullptr),"visible-fragment render failed");
        verifyDamage(raster);
        require(raster.image().pixelColor(25,54).alpha()>170
                && raster.image().pixelColor(25,72).alpha()==0,
                "red path should stay visible until entering bottom HUD");
        require(raster.image().pixelColor(43,80).alpha()>0
                && raster.image().pixelColor(35,80).alpha()==0,
                "partially visible node glow should clip, not disappear or cover HUD");
        require(raster.image().pixelColor(80,2).alpha()>0,
                "part of a glow with its center offscreen should remain visible");
        require(raster.image().pixelColor(30,30).alpha()>170
                && raster.image().pixelColor(130,30).alpha()>170
                && raster.image().pixelColor(80,30).alpha()==0,
                "tooltip must clip only the covered stroke fragment");
        require(raster.image().pixelColor(80,95).alpha()>170
                && raster.image().pixelColor(80,98).alpha()==0,
                "offscreen path endpoint should retain its visible stroke");
        auto hidden=clipped;
        hidden["clip_regions"]=QJsonArray{};
        require(raster.render(clippedSize,1,hidden,nullptr),"empty visible mask failed");
        require(raster.image().pixelColor(25,54).alpha()==0,
                "empty visible mask must not paint stale pixels");
    }

    QImage power(100,60,QImage::Format_ARGB32_Premultiplied);
    power.fill(Qt::transparent);
    power.setPixelColor(30,20,QColor(40,255,80));
    power.setPixelColor(31,20,QColor(255,255,255,180));
    power.setPixelColor(90,50,QColor(255,0,0)); // not an actual visible node
    require(raster.render(QSize(100,60),1,object(R"JSON({
      "matrix":[1,0,0,1,10,5],"frame_id":42,"power_layer":true,
      "source_rect":{"x":0,"y":0,"width":100,"height":60},
      "power_clip":[{"x":35,"y":15,"width":20,"height":20}],
      "nodes":[],"paths":[]
    })JSON"),&power), "live power frame failed");
    require(raster.image().pixelColor(40,25)==QColor(40,255,80),"power label did not preserve actual site pixels");
    require(raster.image().pixelColor(41,25).alpha()==180,"power marker lost source alpha");
    require(raster.image().pixelColor(99,55).alpha()==0,"power leaked outside verified game node regions");
    require(raster.image().pixelColor(20,15).alpha()==0,"previous comparison leaked into power frame");
    require(raster.render(QSize(100,60),1,object(R"JSON({
      "matrix":[1,0,0,1,30,10],"frame_id":42,"power_layer":true,
      "source_rect":{"x":0,"y":0,"width":100,"height":60},
      "power_clip":[{"x":55,"y":20,"width":20,"height":20}],
      "nodes":[],"paths":[]
    })JSON"),&power),"moved power frame failed");
    require(raster.image().pixelColor(40,25).alpha()==0,"power pixels survived a pan");
    require(raster.image().pixelColor(60,30)==QColor(40,255,80),"power pixels did not follow the camera");
    // A batching optimization may reorder only geometrically disjoint
    // strokes. Compare the production frame byte-for-byte with the former
    // sequential drawing contract, including overlapping, fractional paths
    // of different colors and widths.
    const QSize comparisonSize(480,300);
    const QRectF comparisonClip(7.3,6.4,461.1,281.6);
    QJsonArray comparisonPaths;
    QImage sequential(comparisonSize,QImage::Format_ARGB32_Premultiplied);
    sequential.fill(Qt::transparent);
    {
        QPainter reference(&sequential);
        reference.setRenderHint(QPainter::Antialiasing);
        reference.setClipRect(comparisonClip);
        reference.setBrush(Qt::NoBrush);
        for (int i=0;i<220;++i) {
            const double x=9.25+(i%22)*20.5;
            const double y=10.37+(i/22)*28.4;
            const QPointF a(x,y),b(x+15.4,y+3.2),c(x+22.3,y+8.7);
            const double stroke=i%3?4.5:7.25;
            const QColor color(i%2?"#00e5ff":"#ff3545");
            const QString kind=i%2?"missing":"incorrect";
            comparisonPaths.append(QJsonObject{
                {"points",QJsonArray{QJsonArray{a.x(),a.y()},QJsonArray{b.x(),b.y()},QJsonArray{c.x(),c.y()}}},
                {"width",stroke},{"kind",kind},{"color",color.name()}});
            QPainterPath geometry;geometry.moveTo(a);geometry.lineTo(b);geometry.lineTo(c);
            QColor painted=color;painted.setAlpha(0xc8);
            reference.setPen(QPen(painted,stroke,Qt::SolidLine,Qt::RoundCap,Qt::RoundJoin));
            reference.drawPath(geometry);
        }
    }
    const QJsonObject comparisonProjection{{"nodes",QJsonArray{}},{"paths",comparisonPaths},
        {"clip",QJsonObject{{"x",comparisonClip.x()},{"y",comparisonClip.y()},
            {"width",comparisonClip.width()},{"height",comparisonClip.height()}}}};
    require(raster.render(comparisonSize,1,comparisonProjection,nullptr),"fractional path frame failed");
    verifyDamage(raster);
    require(raster.image()==sequential,"path optimization changed sequential alpha or coverage");

    // Power clipping uses the union of verified rectangles at device-pixel
    // centers. Compare against the unconstrained Qt sampler and independent
    // geometric mask, including overlapping fractional bounds and DPRs.
    for (double deviceScale : {1.,1.25,2.}) {
        const QSize logical(240,160);
        const QSize pixels(int(logical.width()*deviceScale),int(logical.height()*deviceScale));
        QImage solid(logical,QImage::Format_ARGB32_Premultiplied);
        solid.fill(QColor(30,210,100,190));
        QJsonArray allowedRects;
        std::vector<QRectF> clampedRects;
        const QRectF outer(3.13,4.38,231.62,149.69);
        for (int i=0;i<120;++i) {
            const double x=std::fmod(i*17.73,236.)-.21;
            const double y=std::fmod(i*29.19,158.)+.37;
            const QRectF r(x,y,8.25+(i%5)*1.47,7.39+(i%7)*.91);
            allowedRects.append(QJsonObject{{"x",r.x()},{"y",r.y()},{"width",r.width()},{"height",r.height()}});
            const auto clamped=r.intersected(outer);
            if (!clamped.isEmpty()) clampedRects.push_back(clamped);
        }
        QImage expected(pixels,QImage::Format_ARGB32_Premultiplied);
        expected.fill(Qt::transparent);
        {
            QPainter painter(&expected);
            painter.setRenderHint(QPainter::SmoothPixmapTransform);
            painter.setWorldTransform(QTransform(deviceScale,0,0,deviceScale,0,0));
            painter.drawImage(QRectF(QPointF(0,0),QSizeF(logical)),solid);
        }
        for (int y=0;y<pixels.height();++y) for (int x=0;x<pixels.width();++x) {
            const QPointF p((x+.5)/deviceScale,(y+.5)/deviceScale);
            const bool allowed=std::any_of(clampedRects.begin(),clampedRects.end(),[&](const QRectF &r) {
                return p.x()>=r.left()&&p.x()<r.right()&&p.y()>=r.top()&&p.y()<r.bottom();
            });
            if (!allowed) expected.setPixel(x,y,0);
        }
        const QJsonObject projection{{"matrix",QJsonArray{1,0,0,1,0,0}},{"power_layer",true},
            {"source_rect",QJsonObject{{"x",0},{"y",0},{"width",240},{"height",160}}},
            {"clip",QJsonObject{{"x",outer.x()},{"y",outer.y()},{"width",outer.width()},{"height",outer.height()}}},
            {"power_clip",allowedRects},{"nodes",QJsonArray{}},{"paths",QJsonArray{}}};
        require(raster.render(logical,deviceScale,projection,&solid),"fractional power frame failed");
        require(raster.image()==expected,"power clip did not preserve the verified pixel-center union");
    }

    // Sparse image culling must never alter genuine image pixels or clipped
    // transparency. Exercise fractional up/downsampling, non-unit source
    // rectangles, tile boundaries, image mutation, and repeated camera updates.
    {
        const QSize logical(312,227),sourceSize(137,93);
        QImage sparse(sourceSize,QImage::Format_ARGB32_Premultiplied);
        sparse.fill(Qt::transparent);
        auto seed=[&](int offset) {
            for (int i=0;i<47;++i) {
                const int x=(i*23+offset)%sourceSize.width(),y=(i*19+offset)%sourceSize.height();
                sparse.setPixelColor(x,y,QColor(40+i*3,200-i*2,90+i,40+i*4));
            }
        };
        seed(0);
        const QRectF placement(7.31,3.9,270.6,191.4);
        const std::vector<QRectF> allowed{{3.2,11.8,94.1,188.5},{59.7,21.5,140.4,111.2},
            {204.3,4.5,107.2,203.9},{87.8,176.3,133.6,49.8}};
        QJsonArray clips;
        for (const auto &r:allowed) clips.append(QJsonObject{{"x",r.x()},{"y",r.y()},{"width",r.width()},{"height",r.height()}});
        for (int pass=0;pass<6;++pass) {
            if (pass==3) seed(9); // cache invalidates even if QImage object is reused
            const double dpr=pass==1?1.25:pass==2?2.:1.;
            const double sx=pass==5?.013:pass==2?.23:pass==4?2.4:.83+pass*.13;
            const double sy=pass==5?.017:pass==2?.37:pass==4?1.8:.96-pass*.07;
            const double tx=pass==5?85.3:-3.27+pass*7.13,ty=pass==5?69.2:5.4-pass*9.27;
            const QSize pixels(int(logical.width()*dpr),int(logical.height()*dpr));
            QImage expected(pixels,QImage::Format_ARGB32_Premultiplied);
            expected.fill(Qt::transparent);
            {
                QPainter painter(&expected);
                painter.setRenderHint(QPainter::SmoothPixmapTransform);
                painter.setWorldTransform(QTransform(dpr*sx,0,0,dpr*sy,dpr*tx,dpr*ty));
                painter.drawImage(placement,sparse);
            }
            for (int y=0;y<pixels.height();++y) for (int x=0;x<pixels.width();++x) {
                const QPointF p((x+.5)/dpr,(y+.5)/dpr);
                const bool inside=std::any_of(allowed.begin(),allowed.end(),[&](const QRectF &r) {
                    return p.x()>=r.left()&&p.x()<r.right()&&p.y()>=r.top()&&p.y()<r.bottom();
                });
                if (!inside) expected.setPixel(x,y,0);
            }
            QJsonObject projection{{"matrix",QJsonArray{sx,0,0,sy,tx,ty}},{"power_layer",true},
                {"source_rect",QJsonObject{{"x",placement.x()},{"y",placement.y()},{"width",placement.width()},{"height",placement.height()}}},
                {"power_clip",clips},{"nodes",QJsonArray{}},{"paths",QJsonArray{}}};
            require(raster.render(logical,dpr,projection,&sparse),"sparse power frame failed");
            verifyDamage(raster);
            // Qt's fixed-point bilinear span boundaries can change the
            // premultiplied integer rounding by one channel value. Require
            // strict zero outside the mask and preserve all other values
            // to that one-in-255 sampling tolerance.
            for (int y=0;y<pixels.height();++y) for (int x=0;x<pixels.width();++x) {
                const QPointF p((x+.5)/dpr,(y+.5)/dpr);
                const bool inside=std::any_of(allowed.begin(),allowed.end(),[&](const QRectF &r) {
                    return p.x()>=r.left()&&p.x()<r.right()&&p.y()>=r.top()&&p.y()<r.bottom();
                });
                const QRgb a=raster.image().pixel(x,y),b=expected.pixel(x,y);
                require(inside || a==0,"sparse culling leaked outside verified game regions");
                require(std::max({std::abs(qRed(a)-qRed(b)),std::abs(qGreen(a)-qGreen(b)),
                    std::abs(qBlue(a)-qBlue(b)),std::abs(qAlpha(a)-qAlpha(b))})<=1,
                    "sparse power culling changed genuine transformed image pixels");
            }
        }
    }
    for (int i=1;i<argc;++i) verifyRealEffects(QString::fromLocal8Bit(argv[i]));
    std::cout << "Native projection pixel tests passed\n";
}
