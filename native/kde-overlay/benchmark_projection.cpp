#include "projection_renderer.h"

#include <QCoreApplication>
#include <QElapsedTimer>
#include <QJsonDocument>
#include <QPainter>
#include <algorithm>
#include <iostream>
#include <cstdlib>
#include <vector>

using overexile::ProjectionRaster;

namespace {
constexpr int Width=2560, Height=1440;
const QSize Viewport(Width,Height);

QJsonObject fixture(int count, bool power, QImage &source)
{
    source=QImage(Viewport,QImage::Format_ARGB32_Premultiplied);
    source.fill(Qt::transparent);
    QPainter painter(&source);
    painter.setRenderHint(QPainter::Antialiasing);
    QJsonArray nodes,paths,clips;
    QPointF previous;
    const int cols=40;
    const int rows=(count+cols-1)/cols;
    for (int i=0;i<count;++i) {
        const double x=350+(i%cols)*(1840.0/cols)+std::sin(i*1.7)*5+.23;
        const double y=120+(i/cols)*(1200.0/rows)+std::cos(i*.9)*5+.37;
        const QColor marker(i%2 ? QColor("#00e5ff") : QColor("#ff3545"));
        nodes.append(QJsonObject{{"x",x},{"y",y},{"r",9.5},{"kind",i%2?"missing":"incorrect"},
                                 {"color",marker.name()}});
        clips.append(QJsonObject{{"x",x-36.2},{"y",y-28.4},{"width",72.4},{"height",40.8}});
        if (i>0 && i%cols!=0) {
            paths.append(QJsonObject{{"points",QJsonArray{
                QJsonArray{previous.x(),previous.y()},
                QJsonArray{(previous.x()+x)*.5,(previous.y()+y)*.5+3},
                QJsonArray{x,y}}},{"width",4.5},{"kind",i%2?"missing":"incorrect"},{"color",marker.name()}});
        }
        previous=QPointF(x,y);
        // A sparse RGBA bitmap comparable to the site's power effect:
        // glow/outline colors and small glyph-sized strokes, not opaque fill.
        painter.setPen(QPen(QColor(90,255,110,200),2));
        painter.setBrush(Qt::NoBrush);
        painter.drawEllipse(previous,7,7);
        painter.drawLine(QPointF(x-17,y-19),QPointF(x+17,y-19));
        painter.drawLine(QPointF(x-17,y-15),QPointF(x+12,y-15));
    }
    return QJsonObject{{"matrix",QJsonArray{1.013,0,0,.997,4.3,-2.1}},
        {"source_rect",QJsonObject{{"x",0},{"y",0},{"width",Width},{"height",Height}}},
        {"clip",QJsonObject{{"x",330},{"y",85},{"width",1840},{"height",1300}}},
        {"power_layer",power},{"power_clip",clips},{"nodes",nodes},{"paths",paths}};
}

void measure(int count,bool power,const char *subset="all",const QString &sourcePath={},int comparisonCount=-1)
{
    QImage source;
    QJsonObject projection=fixture(count,power,source);
    if (!sourcePath.isEmpty()) {
        source=QImage(sourcePath).convertToFormat(QImage::Format_ARGB32_Premultiplied);
        if (source.isNull()) {
            std::cerr<<"Could not read effect image: "<<sourcePath.toStdString()<<'\n';
            std::exit(1);
        }
    }
    if (comparisonCount>=0) {
        auto nodes=projection["nodes"].toArray(),paths=projection["paths"].toArray();
        while (nodes.size()>comparisonCount) nodes.removeLast();
        while (paths.size()>comparisonCount) paths.removeLast();
        projection["nodes"]=nodes; projection["paths"]=paths;
    }
    if (QByteArray(subset)=="nodes" || QByteArray(subset)=="power")
        projection["paths"]=QJsonArray{};
    if (QByteArray(subset)=="paths" || QByteArray(subset)=="power")
        projection["nodes"]=QJsonArray{};
    QByteArray bytes=QJsonDocument(projection).toJson(QJsonDocument::Compact);
    ProjectionRaster raster;
    std::vector<double> jsonTimes,rasterTimes;
    int iterations=80;
    if (const int requested=qEnvironmentVariableIntValue("OVEREXILE_BENCH_ITERATIONS");requested>0) iterations=requested;
    for(int i=0;i<iterations+5;++i) {
        QElapsedTimer timer;
        timer.start();
        auto parsed=QJsonDocument::fromJson(bytes).object();
        auto matrix=parsed["matrix"].toArray();
        matrix[4]=i*.83;
        matrix[5]=std::sin(i*.1)*8;
        parsed["matrix"]=matrix;
        qint64 jsonNs=timer.nsecsElapsed();
        timer.restart();
        if(!raster.render(Viewport,1,parsed,power?&source:nullptr))
            std::exit(1);
        qint64 rasterNs=timer.nsecsElapsed();
        if(i>=5) {
            jsonTimes.push_back(jsonNs/1e6);
            rasterTimes.push_back(rasterNs/1e6);
        }
    }
    auto stats=[](std::vector<double> v) {
        std::sort(v.begin(),v.end());
        double sum=0;for(auto t:v)sum+=t;
        return std::vector<double>{sum/v.size(),v[v.size()/2],v[size_t(v.size()*.95)]};
    };
    auto j=stats(jsonTimes),r=stats(rasterTimes);
    std::cout<<"BENCH count="<<count<<" power="<<power<<" subset="<<subset<<" bytes="<<bytes.size()
             <<" effect="<<(sourcePath.isEmpty()?"synthetic":sourcePath.toStdString())
             <<" comparison="<<comparisonCount
             <<" json_ms(avg/median/p95)="<<j[0]<<"/"<<j[1]<<"/"<<j[2]
             <<" raster_ms(avg/median/p95)="<<r[0]<<"/"<<r[1]<<"/"<<r[2]<<'\n';
}
}

int main(int argc,char **argv)
{
    QCoreApplication app(argc,argv);
    if (argc>2 && QByteArray(argv[1])=="--real-power") {
        for (int path=2;path<argc;++path)
            for(int count:{500,1000})
                for (int comparison : {0,75})
                    measure(count,true,"all",QString::fromLocal8Bit(argv[path]),comparison);
        return 0;
    }
    for(int count:{500,1000}) {
        measure(count,false);
        measure(count,true);
    }
    if (argc>1) {
        measure(1000,false,"nodes");
        measure(1000,false,"paths");
        measure(1000,true,"power");
    }
}
