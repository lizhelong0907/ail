def classify(n):
    if n < 0:
        return "neg"
    elif n == 0:
        return "zero"
    elif n < 10:
        return "small"
    else:
        return "big"

nums = [-5, 0, 3, 12]
labels = [classify(n) for n in nums]
assert labels == ["neg", "zero", "small", "big"], labels
print(labels)
