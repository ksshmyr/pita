using Pita.Core;
using Xunit;

namespace Pita.Core.Tests;

public class HistoryTests
{
    [Fact]
    public void Add_同一本文は繰り上げて重複しない()
    {
        var h = new History();
        h.Add("a", 1000);
        h.Add("b", 2000);
        var again = h.Add("a", 3000);
        Assert.Equal(2, h.Count);
        Assert.Equal("a", h.Items[0].Text);
        Assert.Equal(2, again!.UseCount);
    }

    [Fact]
    public void Search_NFKCで全角半角を揃えてAND検索()
    {
        var h = new History();
        h.Add("ＡＢＣ 会議メモ", 1000);
        h.Add("abc 別件", 2000);
        h.Add("関係ない", 3000);
        var result = h.Search("abc 会議");
        Assert.Single(result);
        Assert.Equal("ＡＢＣ 会議メモ", result[0].Text);
    }

    [Fact]
    public void Search_表示は25件まで()
    {
        var h = new History();
        for (var i = 0; i < 40; i++) h.Add($"item{i}", 1000 + i);
        Assert.Equal(25, h.Search("").Count);
        Assert.Equal(40, h.Count);
    }

    [Fact]
    public void Search_半角カナも当たる()
    {
        var h = new History();
        h.Add("ｶﾀｶﾅ", 1000);
        Assert.Single(h.Search("カタカナ"));
    }
}

public class ExcludeTests
{
    [Theory]
    [InlineData("-----BEGIN OPENSSH PRIVATE KEY-----\nabc", ExcludeReason.PrivateKey)]
    [InlineData("password=hunter2secret", ExcludeReason.CredentialAssignment)]
    [InlineData("123456", ExcludeReason.OneTimeCode)]
    public void 除外される(string text, ExcludeReason reason)
    {
        var decision = Exclude.Check(text);
        Assert.True(decision.Excluded);
        Assert.Equal(reason, decision.Reason);
    }

    [Theory]
    [InlineData("兵庫県明石市")]
    [InlineData("https://github.com/ksshmyr/pita")]
    [InlineData("someone@example.com")]
    [InlineData("会議は明日10時から")]
    [InlineData("v1.2.3")]
    public void 除外されない(string text)
    {
        Assert.False(Exclude.Check(text).Excluded);
    }

    [Fact]
    public void GitHubトークン形式は除外()
    {
        // 実トークンではなく形式だけのダミー
        var dummy = "ghp_" + new string('A', 36);
        Assert.Equal(ExcludeReason.KnownToken, Exclude.Check(dummy).Reason);
    }
}
