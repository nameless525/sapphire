"""Day-loss sensitivities for the 300-hour histories. No empirical rates."""
from math import comb, fsum, ceil
from functools import lru_cache

# Daily hours / operating days. Other 100 h studies stay at 2 x 5.
CALENDAR = {10:(2,5), 15:(3,5), 20:(4,5), 24:(4,6), 25:(5,5), 30:(6,5)}


@lru_cache(None)
def fits(days, need, loss):
    """Probability of at least need attended days in days Bernoulli attempts."""
    if days < need:
        return 0.
    if not 0 <= loss <= 1 or need < 0:
        raise ValueError('day loss or demand')
    return min(1., fsum(comb(days, k) * loss**k * (1-loss)**(days-k)
                         for k in range(days-need+1)))


def cdf(rate, weeks, loss, stage, scope):
    long_people, town_and_campaign = {'S':(1,5), 'H':(2,26)}[stage]
    per_day, days = CALENDAR[rate]
    p = fits(days*weeks, ceil(300/per_day), loss)
    if scope == 'site':
        return p  # All Continuity participants at a site lose the same days.
    if scope == 'continuity':
        return p**long_people
    if scope == 'long':
        return p**long_people * fits(weeks*5, 50, loss)**town_and_campaign
    raise ValueError(scope)


def delay(rate, loss, scope='continuity'):
    """Week bins for S + max(H). Independent waves, no rounding of probabilities."""
    if not 0 <= loss <= .10:
        raise ValueError('sensitivity domain 0..10%')
    base = ceil(300/rate)
    dist = [1.]
    for stage in 'SH':
        prior = 0.
        stage_dist = []
        for extra in range(60):
            prob = cdf(rate, base+extra, loss, stage, scope)
            stage_dist.append(max(0., prob-prior))
            prior = prob
            if prob > 1-1e-13:
                break
        if prior < 1-1e-12:
            raise ArithmeticError('tail')
        out = [0.]*(len(dist)+len(stage_dist)-1)
        for i, f in enumerate(dist):
            for j, g in enumerate(stage_dist):
                out[i+j] += f*g
        dist = out
    def quantile(p):
        return next(i for i in range(len(dist)) if fsum(dist[:i+1]) >= p)
    return dict(pace=rate, lost_day=loss, scope=scope, weeks=2*base,
                on_time=dist[0], added_mean=fsum(i*f for i, f in enumerate(dist)),
                added_median=quantile(.5), added_p90=quantile(.90), added_p95=quantile(.95))


def build():
    return [delay(rate, loss, scope) for rate in CALENDAR
            for loss in (0., .005, .01, .02, .05, .10)
            for scope in ('continuity', 'site', 'long')]


if __name__ == '__main__':
    for r in build():
        if r['lost_day'] in (.02,.05):
            print('{pace:2} {scope:11} {lost_day:4.1%}  {on_time:8.3%}  +{added_mean:.2f}  '
                  'p90 +{added_p90}  p95 +{added_p95}'.format(**r))


def weekend(weekday, saturday):
    """All three finish in 13 weeks at 24, independent dates, two loss rates."""
    for p in (weekday,saturday):
        if not 0<=p<=1:
            raise ValueError('loss rate')
    return fsum(comb(13,i) * saturday**i * (1-saturday)**(13-i)
                * fits(65,62+i,weekday) for i in range(4))**3


def at_horizon(rate, weeks, loss):
    """All three Continuity histories fit, with the same horizon for both waves."""
    return cdf(rate,weeks,loss,'S','continuity')*cdf(rate,weeks,loss,'H','continuity')

