#pragma once

#include <QUrl>
#include <QUrlQuery>
#include <QStringList>

namespace overexile {

inline bool secureAuthUrl(const QUrl &url)
{
    return url.isValid() && url.scheme() == QStringLiteral("https")
        && !url.host().isEmpty() && url.port(-1) == -1 && url.userInfo().isEmpty()
        && url.toEncoded().size() <= 16384;
}

inline bool solvedExileOrigin(const QUrl &url)
{
    return secureAuthUrl(url) && url.host() == QStringLiteral("app.solvedexile.com");
}

// These two public authorization endpoints were observed in Solved Exile's
// actual sign-in sheet. Do not accept arbitrary Supabase projects, arbitrary
// external pages, or a redirect to a different site's origin.
inline bool startsSiteAuthentication(const QUrl &url)
{
    if (!secureAuthUrl(url)) return false;
    const bool poe = url.host() == QStringLiteral("www.pathofexile.com")
        && url.path() == QStringLiteral("/oauth/authorize");
    const bool supabase = url.host() == QStringLiteral("xsvkijktgptxcqkndetf.supabase.co")
        && url.path() == QStringLiteral("/auth/v1/authorize");
    if (!poe && !supabase) return false;
    const QUrlQuery query(url);
    const auto returns = query.allQueryItemValues(poe ? QStringLiteral("redirect_uri")
                                                        : QStringLiteral("redirect_to"), QUrl::FullyDecoded);
    if (returns.size() != 1 || !solvedExileOrigin(QUrl(returns.front()))) return false;
    if (poe) return true;
    const auto providers = query.allQueryItemValues(QStringLiteral("provider"), QUrl::FullyDecoded);
    return providers.size() == 1 && (providers.front() == QStringLiteral("google")
        || providers.front() == QStringLiteral("discord") || providers.front() == QStringLiteral("twitch"));
}

// Only used inside an explicitly opened, isolated authentication window.
// The ordinary planner view and its IPC remain restricted to Solved Exile.
inline bool authenticationNavigation(const QUrl &url)
{
    if (url == QUrl(QStringLiteral("about:blank"))) return true;
    if (!secureAuthUrl(url)) return false;
    const QStringList hosts = {QStringLiteral("app.solvedexile.com"),
        QStringLiteral("xsvkijktgptxcqkndetf.supabase.co"),
        QStringLiteral("www.pathofexile.com"), QStringLiteral("pathofexile.com"),
        QStringLiteral("accounts.google.com"), QStringLiteral("discord.com"),
        QStringLiteral("id.twitch.tv"), QStringLiteral("passport.twitch.tv"),
        QStringLiteral("www.twitch.tv")};
    return hosts.contains(url.host());
}

inline bool authenticationReturned(const QUrl &url)
{
    // Let the site's own code consume its callback. Only return automatically
    // after it has navigated back to a clean planner route, without reading
    // or exporting any authentication state, credentials, code or fragment.
    return solvedExileOrigin(url) && !url.hasQuery() && !url.hasFragment()
        && (url.path().section(QLatin1Char('/'), 1, 1) == QStringLiteral("poe1")
            || url.path().section(QLatin1Char('/'), 1, 1) == QStringLiteral("poe2"));
}

inline QString authenticationOrigin(const QUrl &url)
{
    return secureAuthUrl(url) ? QStringLiteral("https://") + url.host() : QStringLiteral("Preparing sign-in…");
}

} // namespace overexile
