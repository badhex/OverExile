#include "auth_navigation.h"
#include <iostream>
#include <cstdlib>

static void require(bool result, const char *message)
{
    if (!result) { std::cerr << message << '\n'; std::exit(1); }
}

int main()
{
    using namespace overexile;
    // Test-only placeholders; these are not actual authorization requests.
    require(startsSiteAuthentication(QUrl("https://www.pathofexile.com/oauth/authorize?redirect_uri=https%3A%2F%2Fapp.solvedexile.com%2Fauth%2Fcallback")), "official PoE sign-in");
    require(startsSiteAuthentication(QUrl("https://xsvkijktgptxcqkndetf.supabase.co/auth/v1/authorize?provider=discord&redirect_to=https%3A%2F%2Fapp.solvedexile.com%2Fpoe2")), "actual Supabase project");
    require(!startsSiteAuthentication(QUrl("https://another.supabase.co/auth/v1/authorize?provider=discord&redirect_to=https://app.solvedexile.com/poe2")), "reject unrelated project");
    require(!startsSiteAuthentication(QUrl("https://www.pathofexile.com/oauth/authorize?redirect_uri=https://example.com/")), "reject unrelated redirect");
    require(!startsSiteAuthentication(QUrl("https://www.pathofexile.com/oauth/authorize?redirect_uri=https://app.solvedexile.com&redirect_uri=https://example.com")), "reject ambiguous redirects");
    require(!startsSiteAuthentication(QUrl("https://www.pathofexile.com.example.com/oauth/authorize?redirect_uri=https://app.solvedexile.com")), "reject deceptive host");
    require(!authenticationNavigation(QUrl("https://app.solvedexile.com@example.com/")), "reject userinfo");
    require(!authenticationNavigation(QUrl("https://accounts.google.com:8443/")), "reject unapproved port");
    require(!authenticationNavigation(QUrl("http://www.pathofexile.com/")), "require TLS");
    require(!authenticationNavigation(QUrl("https://accounts.google.com.example.com/")), "reject suffix tricks");
    require(authenticationNavigation(QUrl("https://discord.com/login")), "official provider login");
    require(authenticationNavigation(QUrl("https://app.solvedexile.com/auth/callback?code=placeholder")), "site callback");
    require(!authenticationReturned(QUrl("https://app.solvedexile.com/poe2?code=placeholder")), "do not close pending callback");
    require(!authenticationReturned(QUrl("https://app.solvedexile.com/poe2#pending")), "do not close pending fragment");
    require(authenticationReturned(QUrl("https://app.solvedexile.com/poe1")), "return to classic planner");
    require(authenticationReturned(QUrl("https://app.solvedexile.com/poe2")), "return to clean planner");
    std::cout << "Authentication navigation policy passed\n";
}
